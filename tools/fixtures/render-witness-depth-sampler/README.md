# Default NEAREST on depth textures

Private GPU witness for #6138. It submits one raster draw that samples two
transient `Depth32Float` attachments with `Sampler::new(Nearest, ClampToEdge)`
and leaves `max_lod` unset. The graph clears the attachments before the draw.
The shader writes sampled depth into red in an offscreen `Rgba8Unorm` target;
it does not depth-test or write depth. A compute node copies the two **raster
output** pixels to a storage buffer for graph readback. It does not sample the
depth attachments itself. The HUD paints the returned RGB bytes, not a second
run of the test or a hard-coded success colour.

## Build, install and run (Linux/Vulkan)

Use the integration bundle referenced by the private in-game inventory. Start
in the checkout containing this fixture commit, with `RESOURCES` set to the
absolute path of prepared 26.3 client resources. Use Rust 1.99.1. Build the
SDK from the fixture's **pinned game commit**, not from the fixture commit:

```sh
root=$PWD
fixture="$root/tools/fixtures/render-witness-depth-sampler"
pin=1082ad1cdb1f714eb08bcabd703cfacb0b58b7c4
scratch=$(mktemp -d)
sdk_base="$root/target/developer-sdk-$pin"  # choose a new path if this exists
git worktree add --detach "$scratch/sdk-source" "$pin"
(
    unset CARGO_TARGET_DIR
    cd "$scratch/sdk-source"
    CARGO_BUILD_JOBS=4 tools/developer_sdk.sh "$sdk_base"
    cargo build --locked -j 4 -p cargo-sunrise-mod
)
export PATH="$scratch/sdk-source/target/debug:$PATH"
export SUNRISE_SDK_BASE="$sdk_base"
export SUNRISE_SDK_TRUSTED_KEY="$(cat "$sdk_base/developer-key.pub")"
```

In the same shell, copy the fixture **outside** a Sunrise checkout so the tool
uses the pinned SDK instead of the current game tree. No files need to be copied
beside the inventory's normal `sunrise-client` binary.

```sh
cp -R "$fixture" "$scratch/mod"
cd "$scratch/mod"
export SUNRISE_HOME="$scratch/home" SUNRISE_LAUNCHER_HOME="$scratch/launcher"
export XDG_DATA_HOME="$scratch/data" XDG_CONFIG_HOME="$scratch/config"
export SUNRISE_NO_AUDIO=1 SUNRISE_LAUNCHER_NO_SELF_UPDATE=1 WGPU_BACKEND=vulkan
mkdir -p "$SUNRISE_HOME" "$SUNRISE_LAUNCHER_HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME"
printf 'Control socket: %s\n' "$scratch/ctl.sock"
cargo sunrise-mod build
cargo sunrise-mod run --resources "$RESOURCES" -- \
    --world RenderProof --creative --offscreen --control-socket "$scratch/ctl.sock" \
    --home "$scratch/home"
```

`build` writes a source package; `run` builds and installs the native library,
assets and `native-mods.json` together with the matching client in
`$scratch/mod/target/sunrise-mod/run/app/`, and launches it with a scratch game
directory. Use no resource packs or shader packs, and leave the HUD visible.

In another terminal set `scratch` to the directory printed above the build.
Use the inventory's `sunrise-ctl` to connect to the running client, not to
launch a second game. Once the world is visible and the checks have finished:

```sh
bin=/box/shared/sunrise/render-int/ingame/bin
ctl() { "$bin/sunrise-ctl" --socket "$scratch/ctl.sock" "$@"; }
ctl state
ctl screenshot "$scratch/depth-sampler.png"
grep 'depth_sampler_witness' "$scratch/home/logs/latest.log"
ctl quit
```

## Expected observation

The top-left HUD panel has columns `0.25` and `0.75` and rows `Expected` and
`Actual`. Compare the interiors of the flat swatches, not their edges or the
labels. The `Actual` row is drawn from the sampled GPU result. Each column has
one verdict and one matching log line, with exact expected and actual RGBA:

| Column | Raster pixel | Expected RGBA | Expected line |
| --- | --- | --- | --- |
| `0.25` (left) | `(2, 2)` | `[64, 0, 0, 255]` | `0.25 PASS expected=[64, 0, 0, 255] actual=[64, 0, 0, 255]` |
| `0.75` (right) | `(6, 2)` | `[191, 0, 0, 255]` | `0.75 PASS expected=[191, 0, 0, 255] actual=[191, 0, 0, 255]` |

Only the two `PASS` lines with both actual swatches present count as success.
If the renderer skips the raster draw, the green raster clear remains and the
actual swatches and log show green `FAIL`. A typed refusal or readback error
prints `FAIL` with `actual=unavailable` and leaves the actual swatches blank.
If validation aborts the frame or game, look for the renderer's pipeline or
wgpu validation error: missing actual swatches, a panel still `Pending`, or
missing `PASS` lines are not evidence of success. The mod submits once and polls
only the same readback ticket; it never retries a failed draw or readback.

This covers raster sampling from transient render-target depth, not world
depth, `R32Float`, or shader-pack layouts. Build and run instructions are
source-derived and have not been exercised for this fixture.
