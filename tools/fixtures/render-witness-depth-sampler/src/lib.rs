use mod_api::{
    BindEntry, BindGroupLayout, BindingKind, ClientHost, ComputePassDescriptor, ComputePipeline,
    DrawBindings, FrameGraphContext, FrameGraphSetupEvent, FramePassDescriptor, FrameTarget, Hooks,
    Identifier, MeshDraw, PipelineBlend, PrimitiveTopology, ReadbackTicket,
    RegisterRenderPipelinesEvent, RegistrationContext, RenderGuiPostEvent, RenderPipeline,
    RenderTargetDepth, RenderTargetDescriptor, Sampler, SamplerAddress, SamplerFilter,
    StorageBufferDescriptor, TextureSource, WorldDepth,
};
use std::sync::Mutex;

const SAMPLE: &str = "depth_sampler_witness:core/sample";
const READ_COLOR: &str = "depth_sampler_witness:read_color";
const CHECKS: [(&str, [u8; 4]); 2] = [("0.25", [64, 0, 0, 255]), ("0.75", [191, 0, 0, 255])];
const COPY_BYTES: u64 = 8;

#[derive(Default)]
enum State {
    #[default]
    Ready,
    Pending(ReadbackTicket),
    Measured([[u8; 4]; 2]),
    Failed,
}

impl State {
    fn fail(reason: &str) -> Self {
        for (label, expected) in CHECKS {
            log::error!("depth_sampler_witness {label} FAIL expected={expected:?} actual=unavailable ({reason})");
        }
        Self::Failed
    }
}

#[derive(Default)]
struct Witness(Mutex<State>);

fn record(host: &dyn ClientHost, graph: &mut dyn FrameGraphContext) -> Result<ReadbackTicket, String> {
    let assets = host.render_assets();
    let raster = assets
        .render_pipeline(&Identifier::parse(SAMPLE).unwrap())
        .map_err(|error| format!("raster pipeline: {error:?}"))?;
    let compute = assets
        .compute_pipeline(&Identifier::parse(READ_COLOR).unwrap())
        .map_err(|error| format!("readback pipeline: {error:?}"))?;
    let color = host
        .create_render_target(&RenderTargetDescriptor::rgba8([8, 4], RenderTargetDepth::None))
        .map_err(|error| format!("RGBA8 target: {error:?}"))?;
    let buffer = host
        .create_storage_buffer(&StorageBufferDescriptor::new(COPY_BYTES).copy_src())
        .map_err(|error| format!("readback buffer: {error:?}"))?;

    let mut clear_depth = |depth| {
        let target = graph
            .create_transient(&RenderTargetDescriptor::rgba8(
                [4, 4],
                RenderTargetDepth::Depth32Float,
            ))
            .map_err(|error| format!("depth target {depth}: {error:?}"))?;
        graph
            .add_pass(
                FramePassDescriptor::new(
                    format!("Clear depth {depth}"),
                    FrameTarget::Transient(target),
                )
                .clear_color_0([0.0; 4])
                .clear_depth(depth),
                &mut |_| {},
            )
            .map_err(|error| format!("depth clear {depth}: {error:?}"))?;
        Ok::<_, String>(target)
    };
    let quarter = clear_depth(0.25)?;
    let three_quarters = clear_depth(0.75)?;

    // One clip-space triangle covers the whole output. Default PositionTexColor layout:
    // three position floats, two unused UV floats, and four unused colour bytes.
    let mut vertices = [0_u8; 3 * 24];
    for (vertex, [x, y]) in vertices
        .chunks_exact_mut(24)
        .zip([[-1.0_f32, -1.0], [3.0, -1.0], [-1.0, 3.0]])
    {
        vertex[..4].copy_from_slice(&x.to_le_bytes());
        vertex[4..8].copy_from_slice(&y.to_le_bytes());
    }
    let bindings = DrawBindings::new()
        .texture("Quarter", TextureSource::TransientTargetDepth(quarter))
        .texture("ThreeQuarters", TextureSource::TransientTargetDepth(three_quarters));
    let mut draw = None;
    graph
        .add_pass(
            FramePassDescriptor::new("Raster sample of depth", FrameTarget::Mod(color))
                .reads(FrameTarget::Transient(quarter))
                .reads(FrameTarget::Transient(three_quarters))
                .clear_color_0([0.0, 1.0, 0.0, 1.0]),
            &mut |pass| {
                draw = Some(pass.draw_vertices(
                    raster,
                    &[&vertices],
                    None,
                    MeshDraw::vertices(0..3),
                    &bindings,
                ));
            },
        )
        .map_err(|error| format!("raster pass: {error:?}"))?;
    draw.ok_or("raster callback did not record")?
        .map_err(|error| format!("raster draw refused: {error:?}"))?;

    let mut ticket = None;
    graph
        .add_compute_pass(
            ComputePassDescriptor::new("Copy raster pixels").reads(FrameTarget::Mod(color)),
            &mut |node| {
                ticket = Some((|| {
                    node.dispatch(
                        compute,
                        &DrawBindings::new()
                            .texture("RasterColor", TextureSource::RenderTargetColor(color, 0))
                            .storage_buffer("Pixels", buffer.slice(0, COPY_BYTES)),
                        [1, 1, 1],
                    )
                    .map_err(|error| format!("pixel copy dispatch: {error:?}"))?;
                    buffer.request_readback(host, 0, COPY_BYTES)
                        .map_err(|error| format!("request readback: {error:?}"))
                })());
            },
        )
        .map_err(|error| format!("pixel copy pass: {error:?}"))?;
    ticket.ok_or_else(|| "compute callback did not record".to_owned())?
}

#[mod_api::sunrise_mod]
impl Hooks for Witness {
    fn register_render_pipelines(
        &self,
        _: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        let nearest = || Sampler::new(SamplerFilter::Nearest, SamplerAddress::ClampToEdge);
        let sample = Identifier::parse(SAMPLE).unwrap();
        let depth_layout = BindGroupLayout::builder()
            .sampler("Quarter", nearest())
            .sampler("ThreeQuarters", nearest())
            .build()
            .unwrap();
        event.register(
            RenderPipeline::new(
                sample.clone(),
                sample,
                PipelineBlend::Opaque,
                WorldDepth::ThroughWalls,
            )
            .topology(PrimitiveTopology::Triangles)
            .depth_stencil(None)
            .optional()
            .bind_group_layout(depth_layout),
        );
        let read_color = Identifier::parse(READ_COLOR).unwrap();
        let copy_layout = BindGroupLayout::builder()
            .sampler("RasterColor", nearest())
            .entry(BindEntry::new(
                "Pixels",
                BindingKind::StorageBuffer {
                    read_only: false,
                    min_size: COPY_BYTES as u32,
                },
            ))
            .build()
            .unwrap();
        event.compute_pipeline(
            ComputePipeline::builder(read_color.clone(), read_color)
                .bind_group_layout(copy_layout)
                .build(),
        );
    }

    fn frame_graph_setup(&self, host: &dyn ClientHost, event: &mut FrameGraphSetupEvent<'_>) {
        let mut state = self.0.lock().unwrap();
        if matches!(*state, State::Ready) {
            *state = match record(host, event.graph) {
                Ok(ticket) => State::Pending(ticket),
                Err(reason) => State::fail(&reason),
            };
        }
    }

    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        let mut state = self.0.lock().unwrap();
        if let State::Pending(ticket) = *state {
            match ticket.poll_readback(host) {
                Ok(None) => {}
                Ok(Some(bytes)) => {
                    if let [r0, g0, b0, a0, r1, g1, b1, a1] = bytes.as_slice() {
                        let pixels = [[*r0, *g0, *b0, *a0], [*r1, *g1, *b1, *a1]];
                        for ((label, expected), actual) in CHECKS.into_iter().zip(pixels) {
                            if actual == expected {
                                log::info!("depth_sampler_witness {label} PASS expected={expected:?} actual={actual:?}");
                            } else {
                                log::error!("depth_sampler_witness {label} FAIL expected={expected:?} actual={actual:?}");
                            }
                        }
                        *state = State::Measured(pixels);
                    } else {
                        *state = State::fail(&format!("expected 8 readback bytes, got {}", bytes.len()));
                    }
                }
                Err(error) => *state = State::fail(&format!("poll readback: {error:?}")),
            }
        }

        let draw = &mut *event.draw;
        draw.fill([8.0, 8.0, 188.0, 98.0], 0xff181818);
        draw.text("Default NEAREST / depth", [14.0, 14.0], 0xffffffff, false);
        draw.text("Expected", [14.0, 47.0], 0xffffffff, false);
        draw.text("Actual", [14.0, 73.0], 0xffffffff, false);
        for (i, (label, expected)) in CHECKS.into_iter().enumerate() {
            let x = 76.0 + i as f32 * 58.0;
            let rgb = |[r, g, b, _]: [u8; 4]| 0xff000000 | u32::from_be_bytes([0, r, g, b]);
            draw.text(label, [x, 28.0], 0xffffffff, false);
            draw.fill([x, 41.0, 44.0, 20.0], rgb(expected));
            let status = match *state {
                State::Measured(pixels) => {
                    draw.fill([x, 67.0, 44.0, 20.0], rgb(pixels[i]));
                    if pixels[i] == expected { "PASS" } else { "FAIL" }
                }
                State::Failed => "FAIL",
                State::Ready | State::Pending(_) => "Pending",
            };
            draw.text(status, [x, 91.0], 0xffffffff, false);
        }
    }
}
