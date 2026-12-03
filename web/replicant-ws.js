// Synchronous WebSocket imports ("replicant_ws") for Reflex Wasm threads.
// One dedicated worker owns every socket. Each Wasm worker talks to it over its
// own MessagePort and blocks on a shared reply slot until the owner answers.
//
//   open(url, length) -> handle > 0, or -1
//   send(handle, bytes, length) -> 0, or -1 (UTF-8 text frame)
//   receive(handle, buffer, capacity, timeout_ms) -> length, 0 timeout, -1 closed, -2 buffer too small
//   close(handle)

const OWNER_NAME = "replicant-ws";

// Page side: startReflex calls connect() once per Wasm worker.
let owner;
export function connect({ memory }) {
    if (!owner) {
        owner = new Worker(import.meta.url, { type: "module", name: OWNER_NAME });
        owner.postMessage({ type: "initialize", memory });
    }
    const { port1, port2 } = new MessageChannel();
    owner.postMessage({ type: "connect", port: port2 }, [port2]);
    return { data: { port: port1 }, transfer: [port1] };
}

// Wasm worker side.
export function createImports({ data: { port } }) {
    const reply = new Int32Array(new SharedArrayBuffer(8));
    const call = request => {
        Atomics.store(reply, 0, 0);
        port.postMessage({ ...request, reply: reply.buffer });
        while (Atomics.load(reply, 0) === 0) Atomics.wait(reply, 0, 0);
        return Atomics.load(reply, 1);
    };
    return {
        open: (pointer, length) => call({ operation: "open", pointer, length }),
        send: (handle, pointer, length) => call({ operation: "send", handle, pointer, length }),
        receive: (handle, pointer, capacity, timeout) => call({ operation: "receive", handle, pointer, capacity, timeout }),
        close: handle => { call({ operation: "close", handle }); },
    };
}

// Owner worker: holds the sockets and answers requests asynchronously.
if (typeof WorkerGlobalScope !== "undefined" && self.name === OWNER_NAME) {
    const encoder = new TextEncoder();
    const decoder = new TextDecoder();
    const sockets = new Map();
    let memory;
    let nextHandle = 1;
    const bytes = (pointer, length) => new Uint8Array(memory.buffer, pointer >>> 0, length >>> 0);
    const finish = (request, value) => {
        const reply = new Int32Array(request.reply);
        Atomics.store(reply, 1, value);
        Atomics.store(reply, 0, 1);
        Atomics.notify(reply, 0);
    };
    // Completes a pending receive when a message or the close arrives.
    const serve = entry => {
        const request = entry.waiter;
        if (!request) return;
        let value;
        if (entry.queue.length) {
            const message = entry.queue[0];
            if (message.length > request.capacity) value = -2;
            else {
                bytes(request.pointer, message.length).set(message);
                entry.queue.shift();
                value = message.length;
            }
        } else if (entry.closed) value = -1;
        else return;
        clearTimeout(request.timer);
        entry.waiter = undefined;
        finish(request, value);
    };
    const operations = {
        open: request => {
            let socket;
            try { socket = new WebSocket(decoder.decode(bytes(request.pointer, request.length).slice())); }
            catch { return finish(request, -1); }
            socket.binaryType = "arraybuffer";
            const handle = nextHandle++;
            const entry = { socket, queue: [], closed: false };
            let opened = false;
            socket.onopen = () => { opened = true; sockets.set(handle, entry); finish(request, handle); };
            socket.onmessage = ({ data }) => {
                entry.queue.push(typeof data === "string" ? encoder.encode(data) : new Uint8Array(data));
                serve(entry);
            };
            socket.onclose = () => {
                if (!opened) return finish(request, -1);
                entry.closed = true;
                serve(entry);
            };
        },
        send: request => {
            const entry = sockets.get(request.handle);
            if (!entry || entry.socket.readyState !== WebSocket.OPEN) return finish(request, -1);
            entry.socket.send(decoder.decode(bytes(request.pointer, request.length).slice()));
            finish(request, 0);
        },
        receive: request => {
            const entry = sockets.get(request.handle);
            if (!entry || entry.waiter) return finish(request, -1);
            entry.waiter = request;
            if (request.timeout >= 0) request.timer = setTimeout(() => {
                if (entry.waiter !== request) return;
                entry.waiter = undefined;
                finish(request, 0);
            }, request.timeout);
            serve(entry);
        },
        close: request => {
            const entry = sockets.get(request.handle);
            sockets.delete(request.handle);
            if (entry) { entry.socket.close(); entry.closed = true; serve(entry); }
            finish(request, 0);
        },
    };
    self.onmessage = ({ data }) => {
        if (data.type === "initialize") memory = data.memory;
        else if (data.type === "connect") data.port.onmessage = ({ data: request }) => operations[request.operation](request);
    };
}
