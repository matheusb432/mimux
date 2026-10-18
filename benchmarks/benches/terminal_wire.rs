use std::{fmt::Display, hint::black_box};

use criterion::{Criterion, criterion_group, criterion_main};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_models::SessionName;
use mimux_wire::{
    pb,
    terminal::{
        TerminalBandwidthMode, TerminalClientFrame, TerminalData, TerminalDimensions,
        TerminalHello, TerminalReconnectPolicy, TerminalRejection, TerminalServerFrame,
        TerminalTarget, decode_terminal_client_frame, decode_terminal_hello,
        decode_terminal_server_frame, decode_terminal_server_frame_with_mode,
        encode_terminal_client_frame, encode_terminal_hello, encode_terminal_output,
        encode_terminal_server_frame,
    },
};
use prost::Message as _;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const PAYLOAD_1B: usize = 1;
const PAYLOAD_64B: usize = 64;
const PAYLOAD_8K: usize = 8 * 1024;
const PAYLOAD_64K: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type")]
enum RawClientControl {
    Resize { cols: u16, rows: u16 },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
enum RawRejection {
    SessionNotFound { session_name: String },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type")]
enum RawServerControl {
    Rejected { error: RawRejection },
    Ended,
}

fn payload(byte_count: usize) -> Vec<u8> {
    (0..byte_count)
        .map(|index| match index % 32 {
            0 => 0x1b,
            1 => b'[',
            2 => b'3',
            3 => b'8',
            4 => b';',
            5 => b'5',
            _ => b'x',
        })
        .collect()
}

fn terminal_data(bytes: &[u8]) -> TerminalData {
    fixture_or_exit(
        TerminalData::try_new(bytes.to_vec()),
        "construct benchmark terminal data",
    )
}

fn fixture_or_exit<T, E>(result: Result<T, E>, context: &str) -> T
where
    E: Display,
{
    match result {
        Ok(value) => value,
        Err(error) => {
            eprintln!("terminal-wire benchmark setup failed: {context}: {error}");
            std::process::exit(2);
        }
    }
}

fn raw_encode(bytes: &[u8]) -> Vec<u8> {
    bytes.to_vec()
}

fn raw_decode(bytes: &[u8]) -> &[u8] {
    bytes
}

fn bench_payload(
    c: &mut Criterion,
    byte_count: usize,
    raw_encode_case: BenchmarkCase,
    protobuf_encode_case: BenchmarkCase,
    raw_decode_case: BenchmarkCase,
    protobuf_decode_case: BenchmarkCase,
) {
    let payload = payload(byte_count);
    let frame = TerminalServerFrame::Output(terminal_data(&payload));
    let raw_encoded = raw_encode(&payload);
    let protobuf_encoded = encode_terminal_server_frame(&frame);

    c.bench_function(raw_encode_case.as_str(), |b| {
        b.iter(|| black_box(raw_encode(black_box(payload.as_slice()))));
    });
    c.bench_function(protobuf_encode_case.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_server_frame(black_box(&frame))));
    });
    c.bench_function(raw_decode_case.as_str(), |b| {
        b.iter(|| black_box(raw_decode(black_box(raw_encoded.as_slice()))));
    });
    c.bench_function(protobuf_decode_case.as_str(), |b| {
        b.iter(|| {
            black_box(decode_terminal_server_frame(black_box(
                protobuf_encoded.as_slice(),
            )))
        });
    });
}

fn bench_client_frame(
    c: &mut Criterion,
    encode_case: BenchmarkCase,
    decode_case: BenchmarkCase,
    frame: &TerminalClientFrame,
) {
    let encoded = encode_terminal_client_frame(frame);
    c.bench_function(encode_case.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_client_frame(black_box(frame))));
    });
    c.bench_function(decode_case.as_str(), |b| {
        b.iter(|| black_box(decode_terminal_client_frame(black_box(encoded.as_slice()))));
    });
}

fn bench_output_encoding(c: &mut Criterion) {
    let mut random = 42_u64;
    let noise = (0..PAYLOAD_64K)
        .map(|_| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random.to_le_bytes()[0]
        })
        .collect::<Vec<_>>();
    for (case, bytes, mode, compressed) in [
        (
            BenchmarkCase::WireOutputStandard64k,
            payload(PAYLOAD_64K),
            TerminalBandwidthMode::Standard,
            false,
        ),
        (
            BenchmarkCase::WireOutputCompressed8k,
            payload(PAYLOAD_8K),
            TerminalBandwidthMode::Low,
            true,
        ),
        (
            BenchmarkCase::WireOutputCompressed64k,
            payload(PAYLOAD_64K),
            TerminalBandwidthMode::Low,
            true,
        ),
        (
            BenchmarkCase::WireOutputIncompressible64k,
            noise,
            TerminalBandwidthMode::Low,
            false,
        ),
    ] {
        let data = terminal_data(&bytes);
        let encoded = encode_terminal_output(&data, mode);
        assert_eq!(encoded.compressed, compressed);
        assert_eq!(
            fixture_or_exit(
                decode_terminal_server_frame_with_mode(encoded.bytes.as_slice(), mode),
                "round-trip terminal output",
            ),
            TerminalServerFrame::Output(data.clone()),
        );
        c.bench_function(case.as_str(), |b| {
            b.iter(|| black_box(encode_terminal_output(black_box(&data), black_box(mode))));
        });
    }
}

fn bench_hello(c: &mut Criterion, hello: &TerminalHello) {
    let encoded = encode_terminal_hello(hello).encode_to_vec();
    c.bench_function(BenchmarkCase::WireClientHelloEncode.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_hello(black_box(hello)).encode_to_vec()));
    });
    c.bench_function(BenchmarkCase::WireClientHelloDecode.as_str(), |b| {
        b.iter(|| {
            black_box(
                pb::TerminalClientHello::decode(black_box(encoded.as_slice()))
                    .map_err(|_| ())
                    .and_then(|hello| decode_terminal_hello(hello).map_err(|_| ())),
            )
        });
    });
}

fn bench_server_frame(
    c: &mut Criterion,
    encode_case: BenchmarkCase,
    decode_case: BenchmarkCase,
    frame: &TerminalServerFrame,
) {
    let encoded = encode_terminal_server_frame(frame);
    c.bench_function(encode_case.as_str(), |b| {
        b.iter(|| black_box(encode_terminal_server_frame(black_box(frame))));
    });
    c.bench_function(decode_case.as_str(), |b| {
        b.iter(|| black_box(decode_terminal_server_frame(black_box(encoded.as_slice()))));
    });
}

fn bench_raw_control<T>(
    c: &mut Criterion,
    encode_case: BenchmarkCase,
    decode_case: BenchmarkCase,
    frame: &T,
) where
    T: DeserializeOwned + Serialize,
{
    let encoded = fixture_or_exit(serde_json::to_vec(frame), "serialize raw control fixture");
    c.bench_function(encode_case.as_str(), |b| {
        b.iter(|| black_box(serde_json::to_vec(black_box(frame))));
    });
    c.bench_function(decode_case.as_str(), |b| {
        b.iter(|| black_box(serde_json::from_slice::<T>(black_box(&encoded))));
    });
}

fn bench_payload_frames(c: &mut Criterion) {
    bench_payload(
        c,
        PAYLOAD_1B,
        BenchmarkCase::WireRawEncode1b,
        BenchmarkCase::WireProtobufEncode1b,
        BenchmarkCase::WireRawDecode1b,
        BenchmarkCase::WireProtobufDecode1b,
    );
    bench_payload(
        c,
        PAYLOAD_64B,
        BenchmarkCase::WireRawEncode64b,
        BenchmarkCase::WireProtobufEncode64b,
        BenchmarkCase::WireRawDecode64b,
        BenchmarkCase::WireProtobufDecode64b,
    );
    bench_payload(
        c,
        PAYLOAD_8K,
        BenchmarkCase::WireRawEncode8k,
        BenchmarkCase::WireProtobufEncode8k,
        BenchmarkCase::WireRawDecode8k,
        BenchmarkCase::WireProtobufDecode8k,
    );
    bench_payload(
        c,
        PAYLOAD_64K,
        BenchmarkCase::WireRawEncode64k,
        BenchmarkCase::WireProtobufEncode64k,
        BenchmarkCase::WireRawDecode64k,
        BenchmarkCase::WireProtobufDecode64k,
    );
}

fn bench_client_controls(
    c: &mut Criterion,
    dimensions: TerminalDimensions,
    session_name: &SessionName,
) {
    bench_raw_control(
        c,
        BenchmarkCase::WireRawClientResizeEncode,
        BenchmarkCase::WireRawClientResizeDecode,
        &RawClientControl::Resize {
            cols: 120,
            rows: 40,
        },
    );
    bench_hello(
        c,
        &TerminalHello {
            target: TerminalTarget::Named(mimux_models::HostSession::local(session_name.clone())),
            dimensions,
            bandwidth_mode: mimux_wire::terminal::TerminalBandwidthMode::Standard,
            visibility: mimux_wire::terminal::TerminalVisibility::Shown,
        },
    );
    bench_client_frame(
        c,
        BenchmarkCase::WireClientResizeEncode,
        BenchmarkCase::WireClientResizeDecode,
        &TerminalClientFrame::Resize(dimensions),
    );
}

fn bench_server_controls(c: &mut Criterion, session_name: &SessionName) {
    bench_server_frame(
        c,
        BenchmarkCase::WireServerHelloEncode,
        BenchmarkCase::WireServerHelloDecode,
        &TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Explicit,
            stream_state: mimux_wire::terminal::TerminalStreamState::Fresh,
            bandwidth_mode: Some(mimux_wire::terminal::TerminalBandwidthMode::Standard),
        },
    );
    let rejection = TerminalServerFrame::Rejected {
        error: TerminalRejection::SessionNotFound {
            session_name: session_name.clone(),
        },
    };
    bench_raw_control(
        c,
        BenchmarkCase::WireRawServerRejectedEncode,
        BenchmarkCase::WireRawServerRejectedDecode,
        &RawServerControl::Rejected {
            error: RawRejection::SessionNotFound {
                session_name: session_name.to_string(),
            },
        },
    );
    let encoded_rejection = encode_terminal_server_frame(&rejection);
    c.bench_function(BenchmarkCase::WireSessionNotFound.as_str(), |b| {
        b.iter(|| {
            black_box(decode_terminal_server_frame(black_box(
                encoded_rejection.as_slice(),
            )))
        });
    });
    bench_server_frame(
        c,
        BenchmarkCase::WireServerRejectedEncode,
        BenchmarkCase::WireServerRejectedDecode,
        &rejection,
    );
    bench_server_frame(
        c,
        BenchmarkCase::WireServerEndedEncode,
        BenchmarkCase::WireServerEndedDecode,
        &TerminalServerFrame::Ended,
    );
    bench_raw_control(
        c,
        BenchmarkCase::WireRawServerEndedEncode,
        BenchmarkCase::WireRawServerEndedDecode,
        &RawServerControl::Ended,
    );
}

fn terminal_wire(c: &mut Criterion) {
    bench_payload_frames(c);
    bench_output_encoding(c);
    let dimensions = fixture_or_exit(
        TerminalDimensions::try_new(120, 40),
        "construct benchmark dimensions",
    );
    let session_name = fixture_or_exit(
        SessionName::try_new("benchmark-terminal".to_owned()),
        "construct benchmark session name",
    );
    bench_client_controls(c, dimensions, &session_name);
    bench_server_controls(c, &session_name);
}

criterion_group! {
    name = benches;
    config = Criterion::default().sample_size(Benchmark::Wire.sample_size());
    targets = terminal_wire
}
criterion_main!(benches);
