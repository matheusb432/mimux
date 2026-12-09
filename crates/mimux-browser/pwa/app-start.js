// Starts the client from the build files Trunk names on this script's element, in place of the
// inline loader Trunk writes by default, which the page's content security policy would refuse.
const start = document.querySelector('script[data-client-wasm]');
const bindings = await import(start.dataset.clientBindings);
const wasm = await bindings.default({ module_or_path: start.dataset.clientWasm });

window.wasmBindings = bindings;
dispatchEvent(new CustomEvent('TrunkApplicationStarted', { detail: { wasm } }));
