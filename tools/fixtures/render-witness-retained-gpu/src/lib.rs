//! A witness for retained mod GPU resources across a same-device resource reload (F3+T, or
//! selecting a resource pack). It draws a labelled grid of flat swatches in `render_gui_post`
//! (green PASS, red FAIL, grey pending, dark grey void) and logs one `PASS`/`FAIL` line per check
//! with the expected and the actual value. A verdict is final: nothing is retried or tolerated.
//!
//! What it witnesses:
//! * Retained storage buffers, render targets and readback tickets keep their contents and
//!   meaning across the reload (checks `A1`, `A2`, `A3`).
//! * Mesh and uniform refs from before the reload stay `Stale` after it, fresh allocations by the
//!   same owner work, and the old refs are still refused after the fresh ones exist (`M1`..`M4`,
//!   `U1`..`U4`).
//!
//! Before the reload it reads the same buffer and target once more (`P1`, `P2`) so a failure
//! after the reload can be told apart from a witness that never worked.
//!
//! The README says how to build, run and trigger the reload.
use log::warn;
use mod_api::{
    BindEntry, BindGroupLayout, BindingKind, BufferError, ClientHost, ClientReloadHost,
    ClientResourcesReloadedEvent, ClientSetupContext, ClientSetupEvent, ComputePassDescriptor,
    ComputePipeline, ComputePipelineError, ComputePipelineRef, DrawBindings, FrameGraphSetupEvent,
    FramePassDescriptor, FrameTarget, Hooks, Identifier, MeshBufferInit, MeshDescriptor, MeshError,
    MeshRef, ReadbackTicket, RegisterRenderPipelinesEvent, RegistrationContext, RenderAssets,
    RenderGuiPostEvent, RenderTargetDescriptor, RenderTargetFormat, RenderTargetRef, Sampler,
    SamplerAddress, SamplerFilter, StorageBufferDescriptor, StorageBufferRef, TextureSource,
    UniformBufferRef,
};
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const ID: &str = "retained_gpu_witness";
pub const VERSION: &str = "0.1.0";

/// Written at offset 0 first; the ticket requested right after copies exactly these bytes.
const FIRST: [u8; 4] = [17, 31, 63, 127];
/// Written at offset 4 and never overwritten.
const QUEUED: [u8; 4] = [91, 62, 33, 4];
/// Overwrites offset 0 after the ticket was requested, so the old ticket's bytes (`FIRST`) differ
/// from what the buffer holds now.
const LATER: [u8; 4] = [0xEE, 0xDD, 0xCC, 0xBB];
/// The target is cleared to this colour once and never again (`[255, 0, 255, 255]` as bytes).
const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const MAGENTA_BYTES: [u8; 4] = [255, 0, 255, 255];
const MESH_BYTES: [u8; 96] = [0; 96];
const UNIFORM_BYTES: [u8; 16] = [0; 16];
/// An unresolved readback is reported as a failure after this many frames.
const DEADLINE_FRAMES: u64 = 600;
/// Frames between two stage actions, so a copy requested in one frame is never in the same frame
/// as the write that follows it.
const STAGE_GAP_FRAMES: u64 = 2;

const SWATCH_PASS: u32 = 0xFF00_FF00;
const SWATCH_FAIL: u32 = 0xFFFF_0000;
const SWATCH_PENDING: u32 = 0xFF80_8080;
const SWATCH_VOID: u32 = 0xFF40_4040;
const TEXT: u32 = 0xFFFF_FFFF;

/// Check ids in grid order: `(id, short label on screen, what it asserts)`.
const CHECKS: [(&str, &str, &str); 13] = [
    ("P1", "buffer", "storage buffer reads [LATER, QUEUED] before the reload"),
    ("P2", "pixel", "render target pixel is the clear colour before the reload"),
    ("A1", "buffer", "storage buffer reads [LATER, QUEUED] after the reload"),
    ("A2", "pixel", "render target pixel is still the clear colour after the reload"),
    ("A3", "old ticket", "readback requested before the reload resolves with the old bytes"),
    ("M1", "old stale", "old mesh ref is Stale after the reload"),
    ("M2", "fresh differs", "fresh mesh ref differs from the old one"),
    ("M3", "fresh write", "write to the fresh mesh succeeds"),
    ("M4", "old stale 2", "old mesh ref is still Stale after the fresh allocation"),
    ("U1", "old stale", "old uniform ref is Stale after the reload"),
    ("U2", "fresh differs", "fresh uniform ref differs from the old one"),
    ("U3", "fresh write", "write to the fresh uniform succeeds"),
    ("U4", "old stale 2", "old uniform ref is still Stale after the fresh allocation"),
];
const P1: usize = 0;
const P2: usize = 1;
const A1: usize = 2;
const A2: usize = 3;
const A3: usize = 4;
const M1: usize = 5;
const M2: usize = 6;
const M3: usize = 7;
const M4: usize = 8;
const U1: usize = 9;
const U2: usize = 10;
const U3: usize = 11;
const U4: usize = 12;

/// Grid rows: a title and the checks in it.
const ROWS: [(&str, &[usize]); 4] = [
    ("before", &[P1, P2]),
    ("6264", &[A1, A2, A3]),
    ("mesh", &[M1, M2, M3, M4]),
    ("uniform", &[U1, U2, U3, U4]),
];

fn pipeline_id() -> Identifier {
    Identifier::parse(&format!("{ID}:probe")).expect("probe pipeline id")
}

fn shader_id() -> Identifier {
    Identifier::parse(&format!("{ID}:retained_probe")).expect("probe shader id")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    Pending,
    Pass,
    Fail,
    Void,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Allocate everything and clear the target.
    Allocate,
    /// Request the ticket that must survive the reload.
    RequestTicket,
    /// Overwrite offset 0 so the ticket's bytes are distinguishable.
    Overwrite,
    /// Read the buffer and the pixel once before the reload.
    Probe,
    /// Waiting for the human to press F3+T.
    Armed,
    /// The reload was evaluated.
    Done,
    /// The run cannot witness anything (a reload came too early, or a setup call was refused).
    Void,
}

#[derive(Clone, Copy)]
struct Resources {
    buffer: StorageBufferRef,
    target: RenderTargetRef,
    mesh: MeshRef,
    uniform: UniformBufferRef,
    /// Receives the sampled pixel before the reload.
    probe_out: StorageBufferRef,
    /// The ticket requested before the reload, once it exists.
    ticket: Option<ReadbackTicket>,
}

struct Pending {
    check: usize,
    ticket: ReadbackTicket,
    expected: Vec<u8>,
    since: u64,
}

struct State {
    stage: Stage,
    last_action: Option<u64>,
    reloads_when_armed: u32,
    resources: Option<Resources>,
    verdicts: [Verdict; CHECKS.len()],
    pending: Vec<Pending>,
    banner: String,
    pipeline: Result<ComputePipelineRef, ComputePipelineError>,
}

impl State {
    fn report(&mut self, check: usize, ok: bool, expected: String, actual: String) {
        if self.verdicts[check] != Verdict::Pending {
            return;
        }
        let (id, _, what) = CHECKS[check];
        self.verdicts[check] = if ok { Verdict::Pass } else { Verdict::Fail };
        warn!(
            "retained_gpu_witness CHECK {id} {} ({what}) expected={expected} actual={actual}",
            if ok { "PASS" } else { "FAIL" }
        );
    }

    fn void(&mut self, why: &str) {
        self.stage = Stage::Void;
        self.banner = format!("INVALID: {why}");
        for (check, verdict) in self.verdicts.iter_mut().enumerate() {
            if *verdict == Verdict::Pending {
                *verdict = Verdict::Void;
                warn!(
                    "retained_gpu_witness CHECK {} VOID ({}) reason={why}",
                    CHECKS[check].0, CHECKS[check].2
                );
            }
        }
        self.pending.clear();
    }

    /// Wait for `ticket` to resolve with `expected`, or fail the check at once when there is no
    /// ticket.
    fn expect_bytes(
        &mut self,
        check: usize,
        expected: &[u8],
        ticket: Result<ReadbackTicket, String>,
        frame: u64,
    ) {
        match ticket {
            Ok(ticket) => self.pending.push(Pending {
                check,
                ticket,
                expected: expected.to_vec(),
                since: frame,
            }),
            Err(why) => self.report(check, false, format!("{expected:?}"), why),
        }
    }

    fn poll(&mut self, host: &dyn ClientHost, frame: u64) {
        for pending in std::mem::take(&mut self.pending) {
            let (ok, actual) = match pending.ticket.poll_readback(host) {
                Ok(Some(bytes)) => (bytes == pending.expected, format!("{bytes:?}")),
                Ok(None) if frame.saturating_sub(pending.since) <= DEADLINE_FRAMES => {
                    self.pending.push(pending);
                    continue;
                }
                Ok(None) => (false, format!("no result after {DEADLINE_FRAMES} frames")),
                Err(error) => (false, format!("poll_readback refused: {error:?}")),
            };
            self.report(pending.check, ok, format!("{:?}", pending.expected), actual);
        }
    }
}

pub struct Witness {
    /// Counts `render_gui_post` calls.
    frame: AtomicU64,
    /// Counts `client_resources_reloaded` calls.
    reloads: AtomicU32,
    state: Mutex<State>,
}

impl Default for Witness {
    fn default() -> Self {
        Self {
            frame: AtomicU64::new(0),
            reloads: AtomicU32::new(0),
            state: Mutex::new(State {
                stage: Stage::Allocate,
                last_action: None,
                reloads_when_armed: 0,
                resources: None,
                verdicts: [Verdict::Pending; CHECKS.len()],
                pending: Vec::new(),
                banner: "starting: stay in the world until ARMED".into(),
                pipeline: Err(ComputePipelineError::Unknown),
            }),
        }
    }
}

impl Witness {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn resolve_pipeline(&self, assets: &dyn RenderAssets) {
        self.state().pipeline = assets.compute_pipeline(&pipeline_id());
    }
}

/// One compute node that reads `res.buffer[0..8]` back (first ticket) and samples texel (0, 0) of
/// `res.target` into `out` and reads that word back (second ticket).
fn probe_pass(
    host: &dyn ClientHost,
    event: &mut FrameGraphSetupEvent<'_>,
    label: &str,
    res: &Resources,
    out: StorageBufferRef,
    pipeline: Result<ComputePipelineRef, ComputePipelineError>,
) -> [Result<ReadbackTicket, String>; 2] {
    let mut tickets = [
        Err("compute node did not run".to_string()),
        Err("compute node did not run".to_string()),
    ];
    let bindings = DrawBindings::new()
        .texture("Probe", TextureSource::RenderTargetColor(res.target, 0))
        .storage_buffer("Out", out.slice(0, 4));
    let recorded = event
        .graph
        .add_compute_pass(ComputePassDescriptor::new(label), &mut |ctx| {
            tickets[0] = res
                .buffer
                .request_readback(host, 0, 8)
                .map_err(|error| format!("request_readback refused: {error:?}"));
            tickets[1] = match pipeline {
                Ok(pipeline) => match ctx.dispatch(pipeline, &bindings, [1, 1, 1]) {
                    Ok(()) => out
                        .request_readback(host, 0, 4)
                        .map_err(|error| format!("request_readback refused: {error:?}")),
                    Err(error) => Err(format!("dispatch refused: {error:?}")),
                },
                Err(error) => Err(format!("compute pipeline unresolved: {error:?}")),
            };
        });
    match recorded {
        Ok(_) => tickets,
        Err(error) => {
            let why = format!("add_compute_pass refused: {error:?}");
            [Err(why.clone()), Err(why)]
        }
    }
}

fn bytes_of(word: &[u8]) -> String {
    format!("{word:?}")
}

#[mod_api::sunrise_mod]
impl Hooks for Witness {
    fn register_render_pipelines(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        let layout = BindGroupLayout::builder()
            .sampler(
                "Probe",
                Sampler::new(SamplerFilter::Nearest, SamplerAddress::ClampToEdge),
            )
            .entry(BindEntry::new(
                "Out",
                BindingKind::StorageBuffer {
                    read_only: false,
                    min_size: 4,
                },
            ))
            .build()
            .expect("probe layout");
        event.compute_pipeline(
            ComputePipeline::builder(pipeline_id(), shader_id())
                .bind_group_layout(layout)
                .build(),
        );
    }

    fn client_setup(&self, context: &mut dyn ClientSetupContext, _: &mut ClientSetupEvent) {
        self.resolve_pipeline(context.render_assets());
    }

    /// Fires after every successful reload, F3+T and pack changes alike. The compute pipeline
    /// handle goes stale on a reload, so it is resolved again; the buffer, target and ticket
    /// are deliberately not touched.
    fn client_resources_reloaded(
        &self,
        context: &dyn ClientReloadHost,
        _: &mut ClientResourcesReloadedEvent,
    ) {
        self.reloads.fetch_add(1, Ordering::SeqCst);
        self.resolve_pipeline(context.render_assets());
    }

    fn frame_graph_setup(&self, host: &dyn ClientHost, event: &mut FrameGraphSetupEvent<'_>) {
        let frame = self.frame.load(Ordering::SeqCst);
        let reloads = self.reloads.load(Ordering::SeqCst);
        let mut guard = self.state();
        let state = &mut *guard;
        if matches!(state.stage, Stage::Done | Stage::Void) {
            return;
        }
        if state.stage != Stage::Armed && reloads > 0 {
            state.void("a reload happened before ARMED; restart the game and wait for ARMED");
            return;
        }
        if state
            .last_action
            .is_some_and(|last| frame < last + STAGE_GAP_FRAMES)
        {
            return;
        }
        match state.stage {
            Stage::Allocate => {
                let buffer = host.create_storage_buffer(&StorageBufferDescriptor::new(8).copy_src());
                let probe_out =
                    host.create_storage_buffer(&StorageBufferDescriptor::new(4).copy_src());
                let target = host.create_render_target(
                    &RenderTargetDescriptor::new([1, 1]).color_target(RenderTargetFormat::Rgba8Unorm),
                );
                let init = [MeshBufferInit::from_bytes(24, &MESH_BYTES)];
                let mesh = host.create_mesh(&MeshDescriptor::new(&init));
                let uniform = host.create_uniform_buffer(&UNIFORM_BYTES);
                let summary = format!(
                    "buffer={buffer:?} probe_out={probe_out:?} target={target:?} mesh={mesh:?} \
                     uniform={uniform:?}"
                );
                let (Ok(buffer), Ok(probe_out), Ok(target), Ok(mesh), Ok(uniform)) =
                    (buffer, probe_out, target, mesh, uniform)
                else {
                    state.void("an allocation before the reload was refused, see the log");
                    warn!("retained_gpu_witness SETUP-FAIL {summary}");
                    return;
                };
                let written = buffer
                    .write_range(host, 0, &[FIRST, QUEUED].concat())
                    .map_err(|error| format!("{error:?}"));
                let cleared = event.graph.add_pass(
                    FramePassDescriptor::new("retained witness clear", FrameTarget::Mod(target))
                        .clear_color_0(MAGENTA),
                    &mut |_| {},
                );
                if let Err(error) = written {
                    state.void("the first buffer write was refused, see the log");
                    warn!("retained_gpu_witness SETUP-FAIL write_range: {error}");
                    return;
                }
                if let Err(error) = cleared {
                    state.void("the target clear pass was refused, see the log");
                    warn!("retained_gpu_witness SETUP-FAIL add_pass: {error:?}");
                    return;
                }
                state.resources = Some(Resources {
                    buffer,
                    target,
                    mesh,
                    uniform,
                    probe_out,
                    ticket: None,
                });
                state.stage = Stage::RequestTicket;
                state.banner = "allocating (1/4)".into();
            }
            Stage::RequestTicket => {
                let Some(res) = state.resources.as_mut() else {
                    return;
                };
                let mut ticket = None;
                let buffer = res.buffer;
                let recorded = event.graph.add_compute_pass(
                    ComputePassDescriptor::new("retained witness old ticket"),
                    &mut |_| ticket = Some(buffer.request_readback(host, 0, 4)),
                );
                match (recorded, ticket) {
                    (Ok(_), Some(Ok(ticket))) => {
                        res.ticket = Some(ticket);
                        state.stage = Stage::Overwrite;
                        state.banner = "requested the old ticket (2/4)".into();
                    }
                    (recorded, ticket) => {
                        state.void("the old ticket could not be requested, see the log");
                        warn!(
                            "retained_gpu_witness SETUP-FAIL ticket recorded={recorded:?} ticket={ticket:?}"
                        );
                        return;
                    }
                }
            }
            Stage::Overwrite => {
                let Some(res) = state.resources else {
                    return;
                };
                if let Err(error) = res.buffer.write_range(host, 0, &LATER) {
                    state.void("the overwrite was refused, see the log");
                    warn!("retained_gpu_witness SETUP-FAIL overwrite: {error:?}");
                    return;
                }
                state.stage = Stage::Probe;
                state.banner = "overwrote the buffer (3/4)".into();
            }
            Stage::Probe => {
                let Some(res) = state.resources else {
                    return;
                };
                let pipeline = state.pipeline;
                let [buffer, pixel] =
                    probe_pass(host, event, "retained witness probe", &res, res.probe_out, pipeline);
                state.expect_bytes(P1, &[LATER, QUEUED].concat(), buffer, frame);
                state.expect_bytes(P2, &MAGENTA_BYTES, pixel, frame);
                state.reloads_when_armed = reloads;
                state.stage = Stage::Armed;
                state.banner = "ARMED: press F3+T now (4/4)".into();
            }
            Stage::Armed => {
                if reloads <= state.reloads_when_armed {
                    return;
                }
                let Some(res) = state.resources else {
                    return;
                };
                // Nothing below touches the old buffer, target or ticket before the old mesh and
                // uniform refs have been tried, and the old mesh and uniform are tried before
                // any fresh allocation exists.
                let old_mesh = res.mesh.write_vertices(host, 0, 0, &[1, 2, 3, 4]);
                state.report(
                    M1,
                    old_mesh == Err(MeshError::Stale),
                    "Err(Stale)".into(),
                    format!("{old_mesh:?}"),
                );
                let old_uniform = res.uniform.write(host, 0, &[1, 2, 3, 4]);
                state.report(
                    U1,
                    old_uniform == Err(BufferError::Stale),
                    "Err(Stale)".into(),
                    format!("{old_uniform:?}"),
                );

                let init = [MeshBufferInit::from_bytes(24, &MESH_BYTES)];
                match host.create_mesh(&MeshDescriptor::new(&init)) {
                    Ok(fresh) => {
                        state.report(
                            M2,
                            fresh != res.mesh,
                            format!("fresh != {:?}", res.mesh),
                            format!("fresh = {fresh:?}"),
                        );
                        let written = fresh.write_vertices(host, 0, 0, &[1, 2, 3, 4]);
                        state.report(M3, written == Ok(()), "Ok(())".into(), format!("{written:?}"));
                    }
                    Err(error) => {
                        let actual = format!("create_mesh refused: {error:?}");
                        state.report(M2, false, "a fresh mesh".into(), actual.clone());
                        state.report(M3, false, "a fresh mesh".into(), actual);
                    }
                }
                let again = res.mesh.write_vertices(host, 0, 0, &[1, 2, 3, 4]);
                state.report(
                    M4,
                    again == Err(MeshError::Stale),
                    "Err(Stale)".into(),
                    format!("{again:?}"),
                );

                match host.create_uniform_buffer(&UNIFORM_BYTES) {
                    Ok(fresh) => {
                        state.report(
                            U2,
                            fresh != res.uniform,
                            format!("fresh != {:?}", res.uniform),
                            format!("fresh = {fresh:?}"),
                        );
                        let written = fresh.write(host, 0, &[1, 2, 3, 4]);
                        state.report(U3, written == Ok(()), "Ok(())".into(), format!("{written:?}"));
                    }
                    Err(error) => {
                        let actual = format!("create_uniform_buffer refused: {error:?}");
                        state.report(U2, false, "a fresh uniform".into(), actual.clone());
                        state.report(U3, false, "a fresh uniform".into(), actual);
                    }
                }
                let again = res.uniform.write(host, 0, &[1, 2, 3, 4]);
                state.report(
                    U4,
                    again == Err(BufferError::Stale),
                    "Err(Stale)".into(),
                    format!("{again:?}"),
                );

                // The old ticket: requested before the reload, polled only now.
                let old_ticket = res
                    .ticket
                    .ok_or_else(|| "no old ticket was ever requested".to_string());
                state.expect_bytes(A3, &FIRST, old_ticket, frame);

                // The old buffer and target through the old refs, with a probe buffer that is
                // itself allocated after the reload.
                match host.create_storage_buffer(&StorageBufferDescriptor::new(4).copy_src()) {
                    Ok(out) => {
                        let pipeline = state.pipeline;
                        let [buffer, pixel] =
                            probe_pass(host, event, "retained witness after reload", &res, out, pipeline);
                        state.expect_bytes(A1, &[LATER, QUEUED].concat(), buffer, frame);
                        state.expect_bytes(A2, &MAGENTA_BYTES, pixel, frame);
                    }
                    Err(error) => {
                        let actual = format!("create_storage_buffer refused: {error:?}");
                        state.report(A1, false, bytes_of(&[LATER, QUEUED].concat()), actual.clone());
                        state.report(A2, false, bytes_of(&MAGENTA_BYTES), actual);
                    }
                }
                state.stage = Stage::Done;
                state.banner = "RELOAD EVALUATED".into();
            }
            Stage::Done | Stage::Void => return,
        }
        state.last_action = Some(frame);
    }

    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        let frame = self.frame.fetch_add(1, Ordering::SeqCst) + 1;
        let mut guard = self.state();
        let state = &mut *guard;
        state.poll(host, frame);
        let draw = &mut *event.draw;
        let (left, top) = (8.0_f32, 8.0_f32);
        draw.text(
            &format!("retained gpu witness: {}", state.banner),
            [left, top],
            TEXT,
            true,
        );
        let legend = [
            (SWATCH_PASS, "PASS"),
            (SWATCH_FAIL, "FAIL"),
            (SWATCH_PENDING, "pending"),
            (SWATCH_VOID, "void"),
        ];
        for (n, (color, label)) in legend.into_iter().enumerate() {
            let x = left + n as f32 * 80.0;
            draw.fill([x, top + 14.0, 10.0, 10.0], color);
            draw.text(label, [x + 14.0, top + 15.0], TEXT, true);
        }
        let (cell_w, cell_h, row_label_w) = (150.0_f32, 30.0_f32, 60.0_f32);
        for (row, (title, checks)) in ROWS.into_iter().enumerate() {
            let y = top + 32.0 + row as f32 * cell_h;
            draw.text(title, [left, y + 9.0], TEXT, true);
            for (col, &check) in checks.iter().enumerate() {
                let x = left + row_label_w + col as f32 * cell_w;
                let color = match state.verdicts[check] {
                    Verdict::Pending => SWATCH_PENDING,
                    Verdict::Pass => SWATCH_PASS,
                    Verdict::Fail => SWATCH_FAIL,
                    Verdict::Void => SWATCH_VOID,
                };
                draw.fill([x, y, 24.0, 24.0], color);
                let (id, short, _) = CHECKS[check];
                draw.text(&format!("{id} {short}"), [x + 28.0, y + 9.0], TEXT, true);
            }
        }
    }
}
