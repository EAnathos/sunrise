# Retained GPU witness

A client-only native mod that makes two regressions visible after a same-device resource reload
(F3+T, or selecting a resource pack): retained storage buffers, render targets and readback tickets
must survive it, and mesh and uniform refs from before it must stay `Stale`.

It adds no API. It uses only mod API that already exists, listed under
[API used](#api-used). Nothing here was compiled or run when it was written: every command below
is inferred from the checked-in sources and from the pipeline-bench packaging notes, not
exercised.

## What it checks

Thirteen checks. Each is reported once, the first verdict is final, and nothing is retried or given
a tolerance.

| Id | Asserts | Expected |
| --- | --- | --- |
| P1 | Before the reload, the storage buffer reads back. | `[238, 221, 204, 187, 91, 62, 33, 4]` |
| P2 | Before the reload, the target's pixel is the clear colour (read by a compute shader). | `[255, 0, 255, 255]` |
| A1 | After the reload, the same buffer ref reads the same bytes. | `[238, 221, 204, 187, 91, 62, 33, 4]` |
| A2 | After the reload, the same target ref still holds the colour. | `[255, 0, 255, 255]` |
| A3 | A readback requested before the reload resolves with the bytes the buffer held when it was requested (not the later overwrite). | `[17, 31, 63, 127]` |
| M1 | The old mesh ref is refused after the reload, before any fresh allocation. | `Err(Stale)` |
| M2 | A fresh mesh by the same owner is not equal to the old ref. | `fresh != old` |
| M3 | A write to the fresh mesh succeeds. | `Ok(())` |
| M4 | The old mesh ref is still refused after the fresh allocation. | `Err(Stale)` |
| U1..U4 | The same four checks for uniform buffers. | as M1..M4 |

The buffer holds `[17, 31, 63, 127, 91, 62, 33, 4]` first. The ticket for bytes `0..4` is requested
a few frames later, and only then are bytes `0..4` overwritten with `[238, 221, 204, 187]`. So the
old ticket's bytes and the buffer's current bytes differ, and a ticket answered from the wrong
place cannot pass. The target is cleared to magenta once and never drawn to again.

## What you see

The mod draws a banner, a legend and a grid of flat swatches in the top left of the world HUD
(`render_gui_post`). The swatches are exact colours: PASS `(0, 255, 0)`, FAIL `(255, 0, 0)`,
pending `(128, 128, 128)`, void `(64, 64, 64)`. Rows: `before` (P1, P2), `6264` (A1, A2, A3),
`mesh` (M1..M4), `uniform` (U1..U4).

1. Right after joining, all swatches are grey and the banner counts stages `(1/4)` to `(4/4)`.
2. When the banner says `ARMED: press F3+T now (4/4)`, P1 and P2 turn green within a few frames.
   The other eleven stay grey. Take the "before" screenshot here.
3. Press F3+T. Within a few frames all eleven remaining swatches turn green and the banner says
   `RELOAD EVALUATED`. Take the "after" screenshot.

A failing check is red, never hidden. If a readback never resolves, its swatch turns red after 600
frames with `no result after 600 frames`.

If the reload happens before `ARMED`, or a setup call is refused, the run cannot witness anything:
the banner says `INVALID`, the unresolved swatches are dark grey, and the log says why. Restart the
game. The witness runs once per launch; a second F3+T is not evaluated.

Keep the HUD visible (not F1), stay in a world, and do not reload before `ARMED`. The mod counts
frames through the GUI hook and stops advancing when it is not drawn.

## The log

One line per check, at `warn` so a level filter does not hide it, in the client log:

```
retained_gpu_witness CHECK A3 PASS (readback requested before the reload resolves with the old bytes) expected=[17, 31, 63, 127] actual=[17, 31, 63, 127]
retained_gpu_witness CHECK M1 FAIL (old mesh ref is Stale after the reload) expected=Err(Stale) actual=Ok(())
```

`VOID` lines (`reason=...`) and `SETUP-FAIL` lines appear only for an invalid run. Search with
`grep retained_gpu_witness`. Whether the log's filter lets `warn` through is unverified; the
screenshot does not depend on it.

## Build, install and run

These steps follow `/box/shared/sunrise/render-int/ingame/INVENTORY.md` ("Standalone adaptation")
with this fixture in place of pipeline-bench. They are inferred and not run. Use a build host for
the SDK and the desktop only for the run.

The SDK must come from the integration commit `1082ad1cdb1f714eb08bcabd703cfacb0b58b7c4`, the
commit this fixture was written against. This fixture's own commit is its child, so build the SDK
in a separate checkout of the parent and copy the fixture out of the fixture commit.

```sh
# From the Sunrise repository, at the commit that adds this fixture.
fixture_dir=$PWD/tools/fixtures/render-witness-retained-gpu
commit=1082ad1cdb1f714eb08bcabd703cfacb0b58b7c4
git worktree add --detach "$PWD/../sdk-checkout" "$commit"
cd "$PWD/../sdk-checkout"
test "$(git rev-parse HEAD)" = "$commit" || exit 1
# Use Rust 1.99.1 (tools/ci/rust-version).
root=$PWD
sdk_base="$root/target/developer-sdk-$commit"    # must be a new path
CARGO_BUILD_JOBS=4 tools/developer_sdk.sh "$sdk_base"
cargo build --locked -j 4 -p cargo-sunrise-mod   # debug: accepts the developer key
export PATH="$root/target/debug:$PATH"
export SUNRISE_SDK_BASE="$sdk_base"              # parent of sdk-$commit/
export SUNRISE_SDK_TRUSTED_KEY="$(cat "$sdk_base/developer-key.pub")"

# Copy the fixture to a scratch directory and adapt it to the standalone native template.
mod_dir=$(mktemp -d)/render-witness-retained-gpu
cp -a "$fixture_dir" "$mod_dir"
cd "$mod_dir"
sed -i '/^api = /d; s/^sunrise = .*/sunrise = "1082ad1cdb1f714eb08bcabd703cfacb0b58b7c4"/' sunrise-mod.toml
sed -i 's|../../../crates/sunrise-mod-api|.sunrise/sdk/api/crates/sunrise-mod-api|' Cargo.toml
cargo sunrise-mod build
```

The shader is already in `assets/retained_gpu_witness/shaders/compute/retained_probe.csh`; nothing
is generated.

Run it with prepared 26.3 resources in `RESOURCES` (an absolute path; never the shared vanilla
tree) and a fresh scratch environment, so no real player data is touched:

```sh
scratch=$(mktemp -d)
export SUNRISE_HOME="$scratch/home" SUNRISE_LAUNCHER_HOME="$scratch/launcher"
export XDG_DATA_HOME="$scratch/data" XDG_CONFIG_HOME="$scratch/config"
export SUNRISE_NO_AUDIO=1 SUNRISE_LAUNCHER_NO_SELF_UPDATE=1 WGPU_BACKEND=vulkan
mkdir -p "$SUNRISE_HOME" "$SUNRISE_LAUNCHER_HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"
cd "$mod_dir"
cargo sunrise-mod run --resources "$RESOURCES" -- --world RenderProof --creative --offscreen
```

`run` stages the matching game, native libraries and `native-mods.json` under
`target/sunrise-mod/run/app/`. To drive it from another terminal or from the desktop, copy that
whole `app/` directory as a set and launch its client through `sunrise-ctl`:

```sh
ctl() { sunrise-ctl --socket "$scratch/ctl.sock" "$@"; }
ctl launch --game "$app/sunrise-client" --world RenderProof --creative --offscreen --wait \
  --game-dir "$scratch/game" --resources "$RESOURCES"
ctl state
ctl screenshot "$scratch/before.png"    # when the banner says ARMED
ctl key f3 down
ctl key t tap
ctl key f3 up
ctl state
ctl screenshot "$scratch/after.png"
grep retained_gpu_witness "$SUNRISE_HOME"/logs/* 2>/dev/null   # or the client log wherever it is written
ctl quit
```

`$app` is the copied `app/` directory and `$scratch/game` must exist. Open `before.png` and
confirm the banner reads `ARMED` before pressing F3+T; if it does not, take another screenshot
first. A pack selection (Options, Resource Packs, Done) triggers the same hook and works in
place of F3+T. Merely switching shader packs does not reload resources and is not a trigger.

## API used

All of it exists on the base commit; nothing was added or changed.

- Hooks (`mod_api::Hooks`): `register_render_pipelines`, `client_setup`,
  `client_resources_reloaded` (the one hook that fires after a successful reload, for F3+T and for
  pack changes, and not at startup), `frame_graph_setup`, `render_gui_post`.
- Registration: `RegisterRenderPipelinesEvent::compute_pipeline`, `ComputePipeline::builder`,
  `BindGroupLayout::builder` with `sampler` and `entry`, `BindEntry`, `BindingKind::StorageBuffer`,
  `Sampler::new`, `SamplerFilter`, `SamplerAddress`.
- Handle lookup: `RenderAssets::compute_pipeline`, called in `client_setup` and again in
  `client_resources_reloaded`, because the pipeline handle goes stale on a reload.
- Host (`ClientHost`): `create_storage_buffer`, `create_render_target`, `create_mesh`,
  `create_uniform_buffer`; descriptors `StorageBufferDescriptor` (`new`, `copy_src`),
  `RenderTargetDescriptor` (`new`, `color_target`), `RenderTargetFormat::Rgba8Unorm`,
  `MeshDescriptor`, `MeshBufferInit::from_bytes`.
- Handles: `StorageBufferRef::{write_range, request_readback, slice}`,
  `ReadbackTicket::poll_readback`, `MeshRef::write_vertices`, `UniformBufferRef::write`; errors
  `MeshError::Stale`, `BufferError::Stale`; `PartialEq` and `Debug` on the refs.
- Frame graph: `FrameGraphSetupEvent` with `add_pass` (`FramePassDescriptor::new`, `clear_color_0`,
  `FrameTarget::Mod`) and `add_compute_pass` (`ComputePassDescriptor::new`, `dispatch`), then
  `DrawBindings::{texture, storage_buffer}` and `TextureSource::RenderTargetColor`.
- Drawing: `RenderGuiPostEvent` with `draw.fill` and `draw.text`.
- The `log` crate for the log lines.

## What this cannot do with the existing API

- **No slot-reuse assertion.** The refs' slot numbers are not readable from public API
  (`Fields::fields` is in `__private`). The witness asserts what is observable: the old ref is
  `Stale` before and after a fresh allocation, and the fresh ref is not equal to the old one. It
  cannot prove that the fresh ref landed in the old ref's slot. Without the #6283 fix a fresh
  ref would equal the old one, which M2 and U2 catch.
- **No readback of mesh or uniform bytes.** A write to a mesh or uniform can only be observed as
  `Ok` or `Stale`.
- **No direct render-target readback.** The pixel is read by a compute shader that samples the
  target into a storage buffer, which is then read back. Whether this fixture's sampler in a
  compute shader translates and validates was not checked; a refusal shows as a red P2 and A2
  with the refusal in the log, not as a pass.
- **`client_resources_reloaded` also fires for server resource packs**, so a server pack applied
  before the first F3+T voids a run or is taken as the reload.
- **No device-loss hook.** Only the same-device reload is witnessed. The different-device case, in
  which old buffers and tickets are expected to be refused, cannot be provoked or detected from
  a mod.
- **No pending write across the reload.** The engine flushes queued storage writes every frame, so
  a write cannot be held across the reload from a mod the way the engine's own test does.
- **The log level is not verified**: the lines are written at `warn` for that reason.
