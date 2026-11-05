(() => {
  const frames = [];
  const Native = window.WebTransport;
  window.WebTransport = class extends Native {
    async createBidirectionalStream(...args) {
      const stream = await super.createBidirectionalStream(...args);
      const original = stream.readable.getReader.bind(stream.readable);
      stream.readable.getReader = (...args) => {
        const reader = original(...args);
        const read = reader.read.bind(reader);
        let pending = new Uint8Array();
        reader.read = async () => {
          const result = await read();
          if (!result.done) {
            const joined = new Uint8Array(pending.length + result.value.length);
            joined.set(pending);
            joined.set(result.value, pending.length);
            pending = joined;
            while (pending.length >= 4) {
              const length = new DataView(pending.buffer, pending.byteOffset).getUint32(0);
              if (pending.length < 4 + length) break;
              const frame = pending.slice(4, 4 + length);
              // Terminal output is field 2 and a compressed terminal frame field 9, both length
              // delimited. Other streams use different payloads.
              if (frame[0] === 18 || frame[0] === 74) frames.push(Array.from(frame));
              pending = pending.slice(4 + length);
            }
          }
          return result;
        };
        return reader;
      };
      return stream;
    }
  };
  window.mimuxNetworkBenchmark = {
    takeFrames: () => frames.splice(0),
    // Headless pages stay visible, so an app switch is simulated through the visibility API.
    setHidden(hidden) {
      if (hidden) {
        Object.defineProperty(document, "hidden", { configurable: true, value: true });
      } else {
        delete document.hidden;
      }
      document.dispatchEvent(new Event("visibilitychange"));
    },
    measure(host, command, burst) {
      const marker = `ready ${command.slice(1).trim()}`;
      return new Promise((resolve, reject) => {
        let started;
        let inputTimer;
        const timeout = setTimeout(() => finish(new Error('terminal input timed out')), 30000);
        const observer = new MutationObserver(() => {
          if (host.querySelector('.xterm-rows')?.textContent.includes(marker)) finish();
        });
        function finish(error) {
          observer.disconnect();
          clearTimeout(timeout);
          clearTimeout(inputTimer);
          if (error) reject(error);
          else resolve(performance.now() - started);
        }
        observer.observe(host, { subtree: true, childList: true, characterData: true });
        const sendInput = () => {
          started = performance.now();
          host.__mimuxTerminal.input(command);
        };
        if (burst) {
          host.__mimuxTerminal.input(`Bburst${command.slice(1)}`);
          inputTimer = setTimeout(sendInput, 25);
        } else {
          sendInput();
        }
      });
    },
  };
})();
