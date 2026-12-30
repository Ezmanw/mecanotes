// What the browser does for the Rust side.
const quiet = (f) => { try { return f(); } catch { return undefined; } };
export const js_get = (k) => quiet(() => localStorage.getItem('mecanotes/' + k)) ?? undefined;
export const js_set = (k, v) => quiet(() => { localStorage.setItem('mecanotes/' + k, v); return true; }) ?? false;

let dbp;
const db = () => dbp ??= new Promise((ok, no) => {
  const r = indexedDB.open('mecanotes', 1);
  r.onupgradeneeded = () => r.result.createObjectStore('rec');
  r.onsuccess = () => ok(r.result);
  r.onerror = () => no(r.error);
});
const store = async (mode) => (await db()).transaction('rec', mode).objectStore('rec');
export const js_rec_put = (k, v) => { const copy = v.slice(); store('readwrite').then((s) => s.put(copy, k)).catch(console.error); };
export const js_rec_get = (k, done) => { store('readonly').then((s) => { const r = s.get(k); r.onsuccess = () => done(r.result); r.onerror = () => done(undefined); }).catch(() => done(undefined)); };
export const js_rec_del = (k) => { store('readwrite').then((s) => s.delete(k)).catch(console.error); };

export const js_buzz = (ms) => { quiet(() => navigator.vibrate?.([...ms])); };
export const js_copy = (t) => { navigator.clipboard?.writeText(t).catch(console.error); };
export const js_can_share = () => !!navigator.share;
export const js_share = (title, text) => { navigator.share?.({ title, text }).catch(() => {}); };
export const js_touch = () => matchMedia('(pointer: coarse)').matches;

let lock;
export const js_awake = async (on) => { try { if (on) lock = await navigator.wakeLock?.request('screen'); else { await lock?.release(); lock = undefined; } } catch { /* not allowed right now */ } };

// Microphone. state: 0 waiting, 1 running, -1 refused
let ctx, stream, chunks = [], state = 0, run = 0;
export const js_mic_start = () => {
  chunks = []; state = 0;
  const me = ++run;
  ctx = new AudioContext();
  const c = ctx;
  (async () => {
    const s = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: true } });
    if (me !== run) { s.getTracks().forEach((t) => t.stop()); return; }
    stream = s;
    const url = URL.createObjectURL(new Blob(["registerProcessor('tap',class extends AudioWorkletProcessor{process(i){if(i[0][0])this.port.postMessage(i[0][0].slice());return true}})"], { type: 'text/javascript' }));
    await c.audioWorklet.addModule(url);
    URL.revokeObjectURL(url);
    const n = new AudioWorkletNode(c, 'tap', { numberOfOutputs: 0 });
    n.port.onmessage = (e) => { if (me === run) chunks.push(e.data); };
    c.createMediaStreamSource(s).connect(n);
    state = 1;
  })().catch((e) => { console.error(e); if (me === run) state = -1; });
};
export const js_mic_stop = () => { run++; stream?.getTracks().forEach((t) => t.stop()); stream = undefined; ctx?.close(); ctx = undefined; };
export const js_mic_rate = () => ctx?.sampleRate ?? 48000;
export const js_mic_state = () => state;
export const js_mic_take = () => {
  const out = new Float32Array(chunks.reduce((n, c) => n + c.length, 0));
  let at = 0;
  for (const c of chunks) { out.set(c, at); at += c.length; }
  chunks = [];
  return out;
};
