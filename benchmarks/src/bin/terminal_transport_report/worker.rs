use std::{env, path::PathBuf, time::Instant};

use anyhow::{Context as _, Result, bail, ensure};
use bytes::Bytes;
use futures_util::{SinkExt as _, StreamExt as _};
use mimux_benchmarks::custom_report::duration_ns;
use mimux_models::SessionName;
use mimux_server::stream::benchmark_support::{BenchmarkProtocol, terminal_echo_router};
use mimux_wire::terminal::{
    TerminalClientFrame, TerminalData, TerminalDimensions, TerminalReconnectPolicy,
    TerminalServerFrame, TerminalTarget, decode_terminal_server_frame,
    encode_terminal_client_frame,
};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

use super::{
    allocator::{begin_measurement, finish_measurement},
    model::{
        BULK_PAYLOAD_BYTES, BULK_TOTAL_BYTES, INTERACTIVE_MESSAGE_COUNT, INTERACTIVE_PAYLOAD_BYTES,
        ProtocolMode, WorkerSample, WorkloadKind,
    },
};

const MODE_ENV: &str = "MIMUX_BENCH_WORKER_MODE";
const WORKLOAD_ENV: &str = "MIMUX_BENCH_WORKER_WORKLOAD";
const READY_PATH_ENV: &str = "MIMUX_BENCH_READY_PATH";
const DONE_PATH_ENV: &str = "MIMUX_BENCH_DONE_PATH";
const BULK_BATCH_MESSAGES: usize = 64;

type BenchmarkSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct WorkerRequest {
    mode: ProtocolMode,
    workload: WorkloadKind,
    ready_path: PathBuf,
    done_path: PathBuf,
}

impl WorkerRequest {
    pub fn from_environment() -> Result<Option<Self>> {
        let Some(mode) = env::var_os(MODE_ENV) else {
            return Ok(None);
        };
        let mode = ProtocolMode::from_env(&mode.to_string_lossy())?;
        let workload = required_environment(WORKLOAD_ENV)?;
        Ok(Some(Self {
            mode,
            workload: WorkloadKind::from_env(&workload)?,
            ready_path: PathBuf::from(required_environment(READY_PATH_ENV)?),
            done_path: PathBuf::from(required_environment(DONE_PATH_ENV)?),
        }))
    }
}

pub fn execute(request: WorkerRequest) -> Result<WorkerSample> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("building the transport benchmark runtime")?;
    runtime.block_on(run(request))
}

async fn run(request: WorkerRequest) -> Result<WorkerSample> {
    let protocol = match request.mode {
        ProtocolMode::RawBaseline => BenchmarkProtocol::RawBaseline,
        ProtocolMode::Protobuf => BenchmarkProtocol::Protobuf,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .context("binding the isolated benchmark server")?;
    let address = listener
        .local_addr()
        .context("reading the isolated benchmark address")?;
    let router = terminal_echo_router(
        protocol,
        env::current_dir().context("resolving the benchmark working directory")?,
    );
    let server = tokio::spawn(async move { axum::serve(listener, router).await });

    let (mut socket, _) = connect_async(format!("ws://{address}/ws"))
        .await
        .context("connecting to the isolated benchmark server")?;
    if request.mode == ProtocolMode::Protobuf {
        perform_handshake(&mut socket).await?;
    }

    let warmup_payload = deterministic_payload(INTERACTIVE_PAYLOAD_BYTES);
    verify_round_trip(&mut socket, request.mode, &warmup_payload).await?;

    let mut latency_samples = match request.workload {
        WorkloadKind::Interactive => Vec::with_capacity(
            usize::try_from(INTERACTIVE_MESSAGE_COUNT)
                .context("interactive sample count does not fit usize")?,
        ),
        WorkloadKind::Bulk => Vec::new(),
    };
    signal(&request.ready_path, "ready")?;
    let allocation_start = begin_measurement();
    let cpu_started = process_cpu_time_ns()?;

    let measured = measure_workload(
        &mut socket,
        request.mode,
        request.workload,
        &mut latency_samples,
    )
    .await?;
    let process_cpu_time_ns = process_cpu_time_ns()?.saturating_sub(cpu_started);

    let allocations = finish_measurement(allocation_start);
    signal(&request.done_path, "done")?;

    let semantic_probe = deterministic_payload(257);
    verify_round_trip(&mut socket, request.mode, &semantic_probe).await?;
    socket.close(None).await.ok();
    server.abort();

    Ok(WorkerSample {
        mode: request.mode,
        workload: request.workload,
        message_count: measured.message_count,
        output_frame_count: measured.output_frame_count,
        payload_bytes_per_message: measured.payload_bytes_per_message,
        total_payload_bytes: measured.total_payload_bytes,
        wall_time_ns: measured.wall_time_ns,
        process_cpu_time_ns,
        latency_samples_ns: latency_samples,
        allocations,
        semantic_probe_passed: true,
    })
}

struct MeasuredWorkload {
    message_count: u64,
    output_frame_count: u64,
    payload_bytes_per_message: usize,
    total_payload_bytes: u64,
    wall_time_ns: u64,
}

async fn measure_workload(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    workload: WorkloadKind,
    latency_samples: &mut Vec<u64>,
) -> Result<MeasuredWorkload> {
    match workload {
        WorkloadKind::Interactive => measure_interactive(socket, mode, latency_samples).await,
        WorkloadKind::Bulk => measure_bulk(socket, mode).await,
    }
}

async fn measure_interactive(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    latency_samples: &mut Vec<u64>,
) -> Result<MeasuredWorkload> {
    let payload = deterministic_payload(INTERACTIVE_PAYLOAD_BYTES);
    let mut total_bytes = 0_u64;
    let mut output_frame_count = 0_u64;
    for _ in 0..INTERACTIVE_MESSAGE_COUNT {
        let started = Instant::now();
        send_input(socket, mode, payload.clone()).await?;
        let received = receive_exact_bytes(socket, mode, payload.len(), None).await?;
        latency_samples.push(duration_ns(started.elapsed()));
        total_bytes = total_bytes.saturating_add(
            u64::try_from(received.bytes).context("interactive byte count overflow")?,
        );
        output_frame_count = output_frame_count.saturating_add(received.frames);
    }
    Ok(MeasuredWorkload {
        message_count: INTERACTIVE_MESSAGE_COUNT,
        output_frame_count,
        payload_bytes_per_message: INTERACTIVE_PAYLOAD_BYTES,
        total_payload_bytes: total_bytes,
        wall_time_ns: latency_samples.iter().copied().sum(),
    })
}

async fn measure_bulk(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
) -> Result<MeasuredWorkload> {
    let payload = deterministic_payload(BULK_PAYLOAD_BYTES);
    let message_count = BULK_TOTAL_BYTES / BULK_PAYLOAD_BYTES;
    ensure!(
        message_count.is_multiple_of(BULK_BATCH_MESSAGES),
        "bulk workload must contain complete batches"
    );
    let started = Instant::now();
    let mut received_total = 0_usize;
    let mut output_frame_count = 0_u64;
    for _ in 0..(message_count / BULK_BATCH_MESSAGES) {
        for _ in 0..BULK_BATCH_MESSAGES {
            send_input(socket, mode, payload.clone()).await?;
        }
        let received =
            receive_exact_bytes(socket, mode, BULK_BATCH_MESSAGES * BULK_PAYLOAD_BYTES, None)
                .await?;
        received_total = received_total.saturating_add(received.bytes);
        output_frame_count = output_frame_count.saturating_add(received.frames);
    }
    Ok(MeasuredWorkload {
        message_count: u64::try_from(message_count).context("bulk message count overflow")?,
        output_frame_count,
        payload_bytes_per_message: BULK_PAYLOAD_BYTES,
        total_payload_bytes: u64::try_from(received_total).context("bulk byte count overflow")?,
        wall_time_ns: duration_ns(started.elapsed()),
    })
}

async fn perform_handshake(socket: &mut BenchmarkSocket) -> Result<()> {
    let hello = TerminalClientFrame::Hello {
        target: TerminalTarget::Named(
            SessionName::try_new(mimux_server::ECHO_TERM)
                .context("constructing the benchmark echo session name")?,
        ),
        dimensions: TerminalDimensions::try_new(120, 40)
            .context("constructing benchmark terminal dimensions")?,
    };
    socket
        .send(Message::binary(encode_terminal_client_frame(&hello)))
        .await
        .context("sending the benchmark terminal hello")?;
    loop {
        match socket
            .next()
            .await
            .context("socket closed before benchmark server hello")?
            .context("receiving benchmark server hello")?
        {
            Message::Binary(encoded) => {
                ensure!(
                    decode_terminal_server_frame(encoded)?
                        == (TerminalServerFrame::Hello {
                            reconnect_policy: TerminalReconnectPolicy::Explicit,
                            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
                        }),
                    "benchmark server returned a non-Hello opening frame"
                );
                return Ok(());
            }
            Message::Ping(_) | Message::Pong(_) => {}
            message => bail!("unexpected benchmark handshake message: {message:?}"),
        }
    }
}

async fn verify_round_trip(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    payload: &Bytes,
) -> Result<()> {
    send_input(socket, mode, payload.clone()).await?;
    let mut observed = Vec::with_capacity(payload.len());
    receive_exact_bytes(socket, mode, payload.len(), Some(&mut observed)).await?;
    ensure!(
        observed.as_slice() == payload.as_ref(),
        "{mode:?} semantic echo probe changed the terminal bytes"
    );
    Ok(())
}

async fn send_input(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    payload: Bytes,
) -> Result<()> {
    let message = match mode {
        ProtocolMode::RawBaseline => Message::Binary(payload),
        ProtocolMode::Protobuf => {
            let data = TerminalData::try_new(payload)?;
            Message::binary(encode_terminal_client_frame(&TerminalClientFrame::Input(
                data,
            )))
        }
    };
    socket
        .send(message)
        .await
        .context("sending benchmark terminal input")
}

async fn receive_exact_bytes(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    expected_bytes: usize,
    mut capture: Option<&mut Vec<u8>>,
) -> Result<ReceivedOutput> {
    let mut received = 0_usize;
    let mut frames = 0_u64;
    while received < expected_bytes {
        let payload = receive_output_chunk(socket, mode).await?;
        frames = frames.saturating_add(1);
        received = received.saturating_add(payload.len());
        ensure!(
            received <= expected_bytes,
            "benchmark echo returned more bytes than requested"
        );
        if let Some(capture) = capture.as_deref_mut() {
            capture.extend_from_slice(&payload);
        }
    }
    Ok(ReceivedOutput {
        bytes: received,
        frames,
    })
}

struct ReceivedOutput {
    bytes: usize,
    frames: u64,
}

enum OutputMessage {
    Output(Bytes),
    Continue,
}

async fn handle_protobuf_output(
    socket: &mut BenchmarkSocket,
    encoded: Bytes,
) -> Result<OutputMessage> {
    match decode_terminal_server_frame(encoded)? {
        TerminalServerFrame::Output(data) => Ok(OutputMessage::Output(data.into_bytes())),
        TerminalServerFrame::Heartbeat => {
            socket
                .send(Message::binary(encode_terminal_client_frame(
                    &TerminalClientFrame::HeartbeatAck,
                )))
                .await
                .context("acknowledging Protobuf benchmark heartbeat")?;
            Ok(OutputMessage::Continue)
        }
        frame => bail!("unexpected benchmark terminal frame: {frame:?}"),
    }
}

async fn handle_output_message(
    socket: &mut BenchmarkSocket,
    mode: ProtocolMode,
    message: Message,
) -> Result<OutputMessage> {
    match (mode, message) {
        (ProtocolMode::RawBaseline, Message::Binary(bytes)) => Ok(OutputMessage::Output(bytes)),
        (ProtocolMode::RawBaseline, Message::Text(text)) if text.contains("Heartbeat") => {
            socket
                .send(Message::text(r#"{"type":"HeartbeatAck"}"#))
                .await
                .context("acknowledging raw benchmark heartbeat")?;
            Ok(OutputMessage::Continue)
        }
        (ProtocolMode::Protobuf, Message::Binary(encoded)) => {
            handle_protobuf_output(socket, encoded).await
        }
        (_, Message::Ping(_) | Message::Pong(_)) => Ok(OutputMessage::Continue),
        (_, message) => bail!("unexpected benchmark terminal message: {message:?}"),
    }
}

async fn receive_output_chunk(socket: &mut BenchmarkSocket, mode: ProtocolMode) -> Result<Bytes> {
    loop {
        let message = socket
            .next()
            .await
            .context("benchmark terminal socket closed during output")?
            .context("receiving benchmark terminal output")?;
        match handle_output_message(socket, mode, message).await? {
            OutputMessage::Output(bytes) => return Ok(bytes),
            OutputMessage::Continue => {}
        }
    }
}

fn deterministic_payload(byte_count: usize) -> Bytes {
    let bytes = (0..byte_count)
        .map(|index| match index % 32 {
            0 => 0x1b,
            1 => b'[',
            2 => b'3',
            3 => b'8',
            4 => b';',
            5 => b'5',
            _ => b'a' + u8::try_from(index % 26).unwrap_or(0),
        })
        .collect::<Vec<_>>();
    Bytes::from(bytes)
}

fn required_environment(key: &str) -> Result<String> {
    env::var(key).with_context(|| format!("worker environment variable {key} is required"))
}

fn signal(path: &PathBuf, value: &str) -> Result<()> {
    std::fs::write(path, value)
        .with_context(|| format!("writing benchmark signal {}", path.display()))
}

fn process_cpu_time_ns() -> Result<u64> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime writes to the valid timespec pointer and does not retain it.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut time) };
    ensure!(result == 0, "reading process CPU time failed");
    let seconds = u64::try_from(time.tv_sec).context("process CPU seconds were negative")?;
    let nanoseconds =
        u64::try_from(time.tv_nsec).context("process CPU nanoseconds were negative")?;
    Ok(seconds
        .saturating_mul(1_000_000_000)
        .saturating_add(nanoseconds))
}
