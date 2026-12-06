# Chained compute: a pod of devices running one model

Status: research and step 0 checklist. Nothing here is built yet.

## Goal

Several devices on one local network (laptops first, phones later) run a model that is too big
for any one of them, and HQ presents them as one model backend. A model that fits on one device
should keep running there.

## What the research says

- Splitting a model adds capacity, not speed. Each generated token costs about one round trip
  between stages, so speed is capped near 1/RTT. Bandwidth is not the limit for decoding (one
  hidden state is roughly 8 to 16 KB per token); prompt prefill is the heavy part.
- Measured bridge round trips (`docs/plans/native-bridge/spike-f/README.md`, `w4-measurements.md`):
  same LAN about 7 ms, phone to computer direct about 31 ms, mobile data about 326 ms, relay only
  about 525 ms. So a split is for direct LAN paths only. No bridge throughput figure exists yet.
- Closest prior art: prima.cpp (pipelined ring, phones included, disk overlap), llama.cpp's RPC
  backend (`rpc-server`, no authentication or encryption, upstream calls it a proof of concept),
  PrivateLM (`orailnoor/cross-platform-llm-client`, MIT): an Android master plus Android and iOS
  workers over llama.cpp RPC.
- Speculative decoding (a small draft model on one device, a big verifier on another) tolerates
  slow links best and is the fallback for non-LAN paths.

## Ideas taken from PrivateLM

1. Radio keep-awake: a worker sends its master one UDP byte every 20 ms on the voice traffic class,
   which stops the Wi-Fi radio dozing between tokens (their iPad: 28 ms average, 111 ms spikes
   idle). Test on our Android helper.
2. Capability probe: free RAM plus a memory-bandwidth benchmark per worker, used as a speed proxy.
3. Planner: fill the fastest device first up to about 75% of its free RAM, leave out devices that
   are not needed (each adds a hop), and ask before sharing a model that fits on the master.
4. iOS worker: link ggml's RPC server into the app and call `ggml_backend_rpc_start_server` on
   Metal. It works only while the app is open and the screen is on.

## Flow for a new device

1. Run the one-line installer with `--pair` (`docs/JOIN_A_MACHINE.md`).
2. Confirm the six digits.
3. Turn on **Share compute** for the device. Behind the toggle: a pinned `rpc-server` runs as a
   login service on loopback, the bridge publishes it as a service for the coordinator only, a
   10 second probe reports RAM, RTT, throughput and speed, and relay-only paths are refused.
4. The coordinator runs `llama-server --rpc <worker>,<worker>` against the forwarded ports.

## Build order

| Step | Result |
| --- | --- |
| 0 | By hand: `rpc-server` on a second machine, a bridge service, `llama-server --rpc`. Measure. |
| 1 | One-line join with a Share compute toggle that installs and supervises `rpc-server`. |
| 2 | Capability card: RAM, RTT, bridge throughput, speed probe. |
| 3 | The pod appears as one backend in the backend chains. |
| 4 | Automatic layer split, restart when a helper drops. |
| later | Android worker (ship `rpc-server` like `hq`), then an iOS foreground worker. |

## Step 0 checklist

The Homebrew `llama.cpp` has no `rpc-server`, and its `llama-server` has no `--rpc` flag. Build
both from the same tag on every machine (RPC versions must match):

```
git clone --depth 1 --branch <tag> https://github.com/ggml-org/llama.cpp && cd llama.cpp
cmake -B build -DGGML_RPC=ON -DGGML_METAL=ON -DLLAMA_CURL=OFF -DCMAKE_BUILD_TYPE=Release
cmake --build build -j --target ggml-rpc-server llama-server llama-bench
```

The RPC target is named `ggml-rpc-server` at the tag used so far (b10210), and older tags call it
`rpc-server`; `cmake --build build --target help | grep rpc` shows which. Check the produced
binary name under `build/bin` and use it in the steps below.

On an Intel Mac, start with `-DGGML_METAL=OFF` (CPU only) and expect CPU speed; try Metal
afterwards and keep it only if it measures faster.

1. Worker: `build/bin/rpc-server -H 127.0.0.1 -p 50052` (loopback only; never `0.0.0.0`).
2. Worker `~/.hq/config.yaml`, then restart `hq bridge serve`:
   ```yaml
   bridge:
     services:
       rpc: 127.0.0.1:50052
   ```
3. Coordinator: add a forward to the worker's `rpc` service on a local loopback port (see
   `BridgeForward` in `crates/hq-core/src/config/bridge.rs`).
4. Baseline: `llama-bench -m model.gguf` on the coordinator alone.
5. Pod: `llama-bench -m model.gguf --rpc 127.0.0.1:<forward port>`, then `llama-server` with the
   same flag. Record tokens/s for prompt and generation, and RTT with the bridge idle.
6. Try a model larger than the coordinator's free memory, and one that fits (expect the single
   device to win).

## Loopback result (2026-11-13, M4 Pro, llama.cpp b10210, Qwen3 8B Q4_K_M, 4.9 GiB)

`rpc-server` and `llama-bench` on the same machine, so this isolates protocol overhead from the
network:

| Run | Prompt (128 tokens) | Generation (32 tokens) |
| --- | ---: | ---: |
| Local Metal only | 362 t/s | 42.6 t/s |
| All layers on the RPC worker | 334 t/s | 41.1 t/s |

The protocol costs about 4% on generation and 8% on prompt processing at zero network latency.
Everything beyond that on a real link is round trips, so LAN RTT decides the rest. One run per
row, no repeats.

Gotcha: started without `-d`, the worker used the CPU/BLAS backend and aborted inside
`ggml_backend_blas_graph_compute` on the first request. Pass the GPU explicitly (`-d MTL0` on
Apple silicon). The installer must always pass a device.

## Open questions

- Bridge throughput on a direct LAN path, and whether the 16 KiB pipe chunk limits it.
- Whether `hq-bridge` builds for iOS.
- How a dropped worker is handled, since the RPC session cannot resume mid-graph.
- Which llama.cpp tag to pin, and how the installer verifies the binary.
