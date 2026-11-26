// Loads Downrange's engine (WebAssembly) and gives the page one function: call(operation, object).
// The engine has no imports. It can't reach the network, the disk or anything else from in here.
'use strict';
(function () {
  const enc = new TextEncoder();
  const dec = new TextDecoder();
  let wasm = null;
  function put(text) {
    const bytes = enc.encode(text);
    const ptr = wasm.downrange_alloc(bytes.length);
    new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }
  function call(op, input) {
    const [opPtr, opLen] = put(op);
    const [inPtr, inLen] = put(JSON.stringify(input || {}));
    const block = wasm.downrange_call(opPtr, opLen, inPtr, inLen);
    wasm.downrange_free(opPtr, opLen);
    wasm.downrange_free(inPtr, inLen);
    const view = new DataView(wasm.memory.buffer);
    const len = view.getUint32(block, true);
    const ok = view.getUint8(block + 4);
    const text = dec.decode(new Uint8Array(wasm.memory.buffer, block + 5, len));
    wasm.downrange_free(block, 5 + len);
    if (!ok) throw new Error(text);
    return JSON.parse(text);
  }
  const ready = fetch('downrange.wasm')
    .then((r) => { if (!r.ok) throw new Error('downrange.wasm: HTTP ' + r.status); return r.arrayBuffer(); })
    .then((bytes) => WebAssembly.instantiate(bytes, {}))
    .then((m) => { wasm = m.instance.exports; });
  window.downrangeEngine = { ready, call };
})();
