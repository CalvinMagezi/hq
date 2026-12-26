// The connection a run is tested over. Every byte the browser sends or gets passes here, so this is
// where a run's mobile data is counted, and where it is made slow or cut off. It shapes what the door
// lets through and lets nothing more through than the door does.
'use strict';
const { Transform } = require('stream');

// `rtt` is a round trip in ms, `down` and `up` are bytes a second, shared by every connection of the
// run. Chosen to be plainly bad, not measured anywhere: 3g is 400/200 kbit/s, 2g is 100/50 kbit/s.
const NETWORKS = {
  online: null,
  '3g': { rtt: 400, down: 50000, up: 25000 },
  '2g': { rtt: 800, down: 12500, up: 6250 },
  // The speed of 3g. The worker also fails every fourth request.
  flaky: { rtt: 400, down: 50000, up: 25000 },
  offline: null,
};
// How far ahead of the link a sender may get before it is held back, in ms.
const AHEAD_MS = 100;

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function createLink() {
  let mode = 'online';
  let bytes = 0;
  const free = { up: 0, down: 0 }; // when the link has sent all it was given
  const sockets = new Set();

  const shape = () => NETWORKS[mode];

  return {
    get mode() { return mode; },
    get offline() { return mode === 'offline'; },
    bytes: () => bytes,
    add(n) { bytes += n; },
    set(next) {
      mode = next;
      free.up = 0;
      free.down = 0;
      // A link that drops takes its open connections with it.
      if (mode === 'offline') for (const s of sockets) s.destroy();
    },
    track(socket) {
      sockets.add(socket);
      socket.on('close', () => sockets.delete(socket));
    },
    // The wait for one round trip, before a connection or a plain request goes out.
    async delay() {
      const n = shape();
      if (n) await sleep(n.rtt);
    },
    // One direction of one connection. `trip` says whether its bytes also take half a round trip.
    pass(dir, trip) {
      const queue = []; // [when, chunk]
      let timer = null;
      let last = 0;
      let ended = null;
      const stream = new Transform({
        transform(chunk, _, done) {
          bytes += chunk.length;
          const n = shape();
          if (!n && queue.length === 0) return done(null, chunk);
          const now = Date.now();
          if (n) free[dir] = Math.max(now, free[dir]) + (chunk.length / n[dir]) * 1000;
          // Never before a chunk that came earlier, whatever the link changed to meanwhile.
          last = Math.max(last, n ? free[dir] + (trip ? n.rtt / 2 : 0) : now);
          queue.push([last, chunk]);
          arm();
          setTimeout(done, n ? Math.max(0, free[dir] - now - AHEAD_MS) : 0);
        },
        flush(done) {
          if (queue.length === 0) return done();
          ended = done;
        },
        destroy(error, done) {
          clearTimeout(timer);
          queue.length = 0;
          done(error);
        },
      });
      function arm() {
        if (timer || queue.length === 0) return;
        timer = setTimeout(() => {
          timer = null;
          while (queue.length > 0 && queue[0][0] <= Date.now()) stream.push(queue.shift()[1]);
          if (queue.length === 0 && ended) ended();
          else arm();
        }, Math.max(0, queue[0][0] - Date.now()));
      }
      return stream;
    },
  };
}

module.exports = { createLink, NETWORKS };
