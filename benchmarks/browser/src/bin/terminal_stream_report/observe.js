(() => {
  const connections = new Set();
  let measurement;
  const NativeWebTransport = window.WebTransport;
  window.WebTransport = class extends NativeWebTransport {
    constructor(...args) {
      super(...args);
      connections.add(this);
      this.closed.then(() => connections.delete(this), () => connections.delete(this));
    }
    async createBidirectionalStream(...args) {
      const stream = await super.createBidirectionalStream(...args);
      let terminal = false;
      const getWriter = stream.writable.getWriter.bind(stream.writable);
      stream.writable.getWriter = (...args) => {
        const writer = getWriter(...args);
        const write = writer.write.bind(writer);
        let first = true;
        writer.write = (chunk) => {
          if (first) {
            first = false;
            // The frame's 32-bit length, then StreamOpen.terminal: field 5, length delimited.
            terminal = chunk[4] === 42;
            if (terminal && measurement) measurement.socket_openings++;
          }
          return write(chunk);
        };
        return writer;
      };
      const getReader = stream.readable.getReader.bind(stream.readable);
      stream.readable.getReader = (...args) => {
        const reader = getReader(...args);
        const read = reader.read.bind(reader);
        const frames = { pending: new Uint8Array(), greeted: false };
        reader.read = async () => {
          const result = await read();
          if (terminal && !result.done) observeFrames(frames, result.value);
          return result;
        };
        return reader;
      };
      return stream;
    }
  };

  // Counts the output frames that `received` completes after the stream's first, the server hello.
  function observeFrames(frames, received) {
    const bytes = new Uint8Array(frames.pending.length + received.length);
    bytes.set(frames.pending);
    bytes.set(received, frames.pending.length);
    const view = new DataView(bytes.buffer);
    let start = 0;
    while (bytes.length - start >= 4) {
      const end = start + 4 + view.getUint32(start);
      if (end > bytes.length) break;
      // TerminalServerFrame.output is field 2 and deflated field 9, both length delimited. After
      // the hello, deflated frames hold output but for rare control frames, so they count without
      // being inflated.
      const tag = bytes[start + 4];
      if (measurement && frames.greeted && (tag === 18 || tag === 74)) {
        const elapsed = performance.now() - measurement.started;
        measurement.first_output_ms ??= elapsed;
        measurement.last_output_ms = elapsed;
        measurement.output_frames++;
        measurement.output_bytes += end - start - 4;
      }
      frames.greeted = true;
      start = end;
    }
    frames.pending = bytes.slice(start);
  }

  function hide() {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  }

  function measure(host, command, resume) {
    const expected = `ready ${command.slice(1).trim()}`;
    const initial = host.__mimuxTerminal;
    const result = {
      started: performance.now(),
      elapsed_ms: 0,
      first_output_ms: null,
      last_output_ms: null,
      output_frames: 0,
      output_bytes: 0,
      socket_openings: 0,
      renderer_replacements: 0,
      frame_gap_ms_max: 0,
    };
    measurement = result;
    return new Promise((resolve, reject) => {
      let previous;
      let frame;
      let finished = false;
      let timer;
      const timeout = setTimeout(() => finish(new Error("terminal marker timed out")), 10000);
      function finish(error) {
        if (finished) return;
        finished = true;
        clearTimeout(timeout);
        clearInterval(timer);
        cancelAnimationFrame(frame);
        observer.disconnect();
        measurement = undefined;
        if (error) {
          reject(error);
        } else {
          result.elapsed_ms = performance.now() - result.started;
          result.renderer_replacements = Number(host.__mimuxTerminal !== initial);
          delete result.started;
          resolve(result);
        }
      }
      function inspect() {
        if (host.querySelector(".xterm-rows")?.textContent.includes(expected)) {
          requestAnimationFrame(() => finish());
        }
      }
      const observer = new MutationObserver(inspect);
      observer.observe(host, { subtree: true, childList: true, characterData: true });
      function tick(now) {
        if (finished) return;
        if (previous !== undefined) result.frame_gap_ms_max = Math.max(result.frame_gap_ms_max, now - previous);
        previous = now;
        frame = requestAnimationFrame(tick);
      }
      frame = requestAnimationFrame(tick);
      if (resume) {
        delete document.hidden;
        document.dispatchEvent(new Event("visibilitychange"));
        // Poll an idempotent fixture command so a reconnect cannot swallow the only probe.
        timer = setInterval(() => host.__mimuxTerminal.input(command), 10);
      } else {
        initial.input(command);
      }
    });
  }

  window.mimuxStreamBenchmark = {
    hide,
    disconnect: () => connections.forEach((connection) => connection.close()),
    measure,
  };
})();
