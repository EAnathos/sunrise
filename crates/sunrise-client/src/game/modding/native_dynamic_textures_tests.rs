#![cfg(test)]
//! A client mod's dynamic textures (`ClientRenderClientHost::create_dynamic_texture`): one GPU
//! texture each, drawn by `GuiCanvas::texture` on the real HUD pipeline, changed by region
//! writes applied in order, and released with the call that made them or with the mod.
use super::Game;
use mod_api::{DynamicTextureError, GuiBlitRegion, Hooks, Identifier, ModEntry};
use mod_platform::testing::with_mods;
use sunrise_client::{
    crash::{ModCall, enter_native_mod},
    gfx::entity_pixel_test::render_hud_frames,
    hud::HudBatch,
};

const SIZE: [u32; 2] = [128, 128];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// A mod with no hook and no mixin: it only uses the API.
struct ApiOnly;

#[mod_api::__subscriptions]
impl Hooks for ApiOnly {}

/// `f` run as mod `id`'s client tick.
fn as_mod<R>(id: &'static str, f: impl FnOnce() -> R) -> R {
    let _call = enter_native_mod(ModCall {
        id,
        hook: "client_tick_post",
        part: None,
    });
    f()
}

fn pixel(pixels: &[u8], x: u32, y: u32) -> [u8; 4] {
    pixels[((y * SIZE[0] + x) * 4) as usize..][..4]
        .try_into()
        .unwrap()
}

/// A hidden offscreen window and renderer on `game`, so the dynamic textures have a device.
fn attach_renderer(game: &mut Game<'_>) -> winit::event_loop::EventLoop<()> {
    let (event_loop, window) = crate::game::native_entity_refs::tests::test_window([640, 480]);
    game.options.offscreen = true;
    game.window = Some(window.clone());
    {
        let renderer = game.new_renderer(window).unwrap();
        game.set_renderer(renderer);
    }
    event_loop
}

/// A batch of the frame's dynamic texture commands and `texture` drawn into `dst`, its whole
/// `tex`-sized image.
fn frame(game: &mut Game<'_>, draws: &[(&Identifier, [f32; 4], [i32; 2])]) -> HudBatch {
    let mut batch = HudBatch::scratch(SIZE);
    game.dynamic_texture_commands(&mut batch.dynamic_commands);
    game.draw_gui_canvas(&mut batch, None, &mut |canvas| {
        for (id, dst, tex) in draws {
            canvas.texture(
                id,
                *dst,
                GuiBlitRegion {
                    uv: [0.0, 0.0],
                    src: *tex,
                    tex: *tex,
                },
                u32::MAX,
            )?;
        }
        Ok(())
    })
    .unwrap();
    batch
}

/// A texture the mod made draws under its id on the real HUD pipeline, a region write changes
/// only the pixels it names in the next frame, and a release ends the draw.
#[test]
#[ignore = "daily"]
fn a_dynamic_texture_draws_through_the_gui_texture_path_and_takes_a_region_update() {
    let mods = vec![ModEntry::new("api-only", Box::new(ApiOnly))];
    with_mods(mods.into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let _event_loop = attach_renderer(game);
            let id = Identifier::parse("api-only:dynamic/panel").unwrap();
            as_mod("api-only", || {
                game.create_dynamic_texture(&id, 4, 4, 1, &GREEN.repeat(16))
            })
            .unwrap();
            assert_eq!(
                as_mod("other", || game.release_dynamic_texture(&id)),
                Err(DynamicTextureError::NotOwned)
            );
            let dst = [16.0, 16.0, 32.0, 32.0];
            let first = frame(game, &[(&id, dst, [4, 4])]);
            as_mod("api-only", || {
                game.update_dynamic_texture_region(&id, 0, [1, 1], [2, 2], &RED.repeat(4))
            })
            .unwrap();
            let second = frame(game, &[(&id, dst, [4, 4])]);
            let frames = render_hud_frames(&[&first, &second], &game.gui.atlas, SIZE)
                .expect("software Vulkan draw");
            // Texel (x, y) of the 4 x 4 image covers 8 x 8 pixels from (16, 16).
            let texel = |x: u32, y: u32| (16 + x * 8 + 4, 16 + y * 8 + 4);
            for (frame, red) in [(&frames[0], false), (&frames[1], true)] {
                for (x, y) in [(0, 0), (3, 3), (0, 3), (3, 0)] {
                    let (px, py) = texel(x, y);
                    assert_eq!(pixel(frame, px, py), GREEN, "texel {x},{y} is untouched");
                }
                for (x, y) in [(1, 1), (2, 1), (1, 2), (2, 2)] {
                    let (px, py) = texel(x, y);
                    assert_eq!(
                        pixel(frame, px, py),
                        if red { RED } else { GREEN },
                        "texel {x},{y}"
                    );
                }
                assert_eq!(pixel(frame, 4, 4), BLACK, "outside the texture");
            }
            as_mod("api-only", || game.release_dynamic_texture(&id)).unwrap();
            assert_eq!(
                as_mod("api-only", || game.release_dynamic_texture(&id)),
                Err(DynamicTextureError::Unknown)
            );
        });
    });
}

/// Any mod may draw any live id (the draw has no owner check), and an id released after its
/// draw was submitted draws vanilla's missing texture, as `TextureManager.release` leaves it.
#[test]
#[ignore = "daily"]
fn a_texture_released_after_its_draw_was_submitted_draws_the_missing_texture() {
    let mods = vec![ModEntry::new("api-only", Box::new(ApiOnly))];
    with_mods(mods.into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let _event_loop = attach_renderer(game);
            let id = Identifier::parse("api-only:dynamic/panel").unwrap();
            as_mod("api-only", || {
                game.create_dynamic_texture(&id, 4, 4, 1, &GREEN.repeat(16))
            })
            .unwrap();
            let created = frame(game, &[]);
            // Submitted while live, as another mod may, then released before the frame draws.
            let mut submitted = frame(game, &[(&id, [16.0, 16.0, 32.0, 32.0], [4, 4])]);
            as_mod("api-only", || game.release_dynamic_texture(&id)).unwrap();
            game.dynamic_texture_commands(&mut submitted.dynamic_commands);
            let frames = render_hud_frames(&[&created, &submitted], &game.gui.atlas, SIZE)
                .expect("software Vulkan draw");
            // `generateMissingImage`: black top left, magenta top right.
            assert_eq!(pixel(&frames[1], 20, 20), BLACK);
            assert_eq!(pixel(&frames[1], 44, 20), [248, 0, 248, 255]);
        });
    });
}

/// A foreign id is `NotOwned`, even where the resource stack has the id (vanilla's textures):
/// the owner check comes first.
#[test]
#[ignore = "daily"]
fn a_foreign_id_is_not_owned_before_the_resource_stack_is_asked() {
    let mods = vec![ModEntry::new("api-only", Box::new(ApiOnly))];
    with_mods(mods.into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let _event_loop = attach_renderer(game);
            let green = GREEN.repeat(16 * 16);
            let make = |game: &mut Game<'_>, id: &str| {
                let id = Identifier::parse(id).unwrap();
                as_mod("api-only", || {
                    game.create_dynamic_texture(&id, 16, 16, 1, &green)
                })
            };
            assert_eq!(
                make(game, "minecraft:textures/gui/icons.png"),
                Err(DynamicTextureError::NotOwned)
            );
            assert_eq!(make(game, "api-only:dynamic/free"), Ok(()));
        });
    });
}

/// A create the device refuses (a side one texel past its limit, which a table bound to a larger
/// `max_side` lets through) leaves the id in the client table with no GPU texture: it draws
/// vanilla's missing texture, and a later update of another size creates it again.
#[test]
#[ignore = "daily"]
fn a_create_the_device_refuses_draws_the_missing_texture() {
    let mods = vec![ModEntry::new("api-only", Box::new(ApiOnly))];
    with_mods(mods.into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let _event_loop = attach_renderer(game);
            let renderer = game.renderer.as_ref().unwrap();
            let (store, limit) = (renderer.hud.dynamic().id(), renderer.max_texture_side());
            let id = Identifier::parse("api-only:dynamic/too-wide").unwrap();
            let wide = limit + 1;
            // The table believes the device is larger than it is; the frame's own bind
            // reads the real limit again, after this create is queued.
            game.dynamic_textures.bind(store, wide);
            game.dynamic_textures
                .create("api-only", &id, [wide, 1], 1, &GREEN.repeat(wide as usize))
                .unwrap();
            let refused = frame(game, &[(&id, [16.0, 16.0, 32.0, 32.0], [wide as i32, 1])]);
            let frames = render_hud_frames(&[&refused], &game.gui.atlas, SIZE)
                .expect("software Vulkan draw");
            // `generateMissingImage`: black top left, magenta top right.
            assert_eq!(pixel(&frames[0], 20, 20), BLACK);
            assert_eq!(pixel(&frames[0], 44, 20), [248, 0, 248, 255]);
            // A different size creates it again, and the texture then draws.
            as_mod("api-only", || {
                game.update_dynamic_texture(&id, 4, 4, &GREEN.repeat(16))
            })
            .unwrap();
            let made = frame(game, &[(&id, [16.0, 16.0, 32.0, 32.0], [4, 4])]);
            let frames =
                render_hud_frames(&[&made], &game.gui.atlas, SIZE).expect("software Vulkan draw");
            assert_eq!(pixel(&frames[0], 20, 20), GREEN);
        });
    });
}

/// The bytes of the first `len` bytes of `buffer`, read back from the device.
fn read_buffer(game: &Game<'_>, buffer: &wgpu::Buffer, len: u64) -> Vec<u8> {
    let renderer = game.renderer.as_ref().unwrap();
    let staging = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("reload witness readback"),
        size: len,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, len);
    renderer.queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |result| result.unwrap());
    renderer
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    staging.slice(..).get_mapped_range().unwrap().to_vec()
}

/// A storage buffer and a render target a mod made before a resource reload, which remakes the
/// renderer on the same device, are the same handles after it: the buffer holds what the mod
/// wrote, a ticket still returns its pre-reload snapshot, and the target takes an offscreen pass
/// (`Renderer::new` on `RendererDevice::Reuse` hands the previous renderer's tables on).
#[test]
#[ignore = "daily"]
fn a_storage_buffer_and_a_render_target_survive_a_reload_on_the_same_device() {
    use mod_api::{
        ClientHost, ComputePassDescriptor, FrameGraphSetupEvent, ReadbackTicket, StorageBufferRef,
    };
    use std::sync::{Arc, OnceLock};

    #[derive(Clone, Default)]
    struct ReadbackProbe {
        buffer: Arc<OnceLock<StorageBufferRef>>,
        ticket: Arc<OnceLock<ReadbackTicket>>,
    }

    #[mod_api::__subscriptions]
    impl Hooks for ReadbackProbe {
        fn frame_graph_setup(&self, host: &dyn ClientHost, event: &mut FrameGraphSetupEvent<'_>) {
            let Some(&buffer) = self.buffer.get() else {
                return;
            };
            if self.ticket.get().is_some() {
                return;
            }
            event
                .graph
                .add_compute_pass(
                    ComputePassDescriptor::new("reload witness snapshot"),
                    &mut |_| {
                        self.ticket
                            .set(buffer.request_readback(host, 0, 16).unwrap())
                            .unwrap();
                    },
                )
                .unwrap();
        }
    }

    let test = "game::native_dynamic_textures_tests::a_storage_buffer_and_a_render_target_survive_a_reload_on_the_same_device";
    crate::game::in_own_process(test, || {
        let _language = sunrise_client::lang::isolate_publication(
            sunrise_client::lang::Language::of("en_us", []),
        );
        let probe = ReadbackProbe::default();
        let mods = vec![ModEntry::new("api-only", Box::new(probe.clone()))];
        with_mods(mods.into(), || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                let _event_loop = attach_renderer(game);
                game.title = None;
                game.screen = super::Screen::Playing;
                let written: Vec<u8> = (1..=16).collect();
                let snapshot = [42; 16];
                let (buffer, target) = as_mod("api-only", || {
                    let buffer = game
                        .create_storage_buffer(
                            &mod_api::StorageBufferDescriptor::new(16).copy_src(),
                        )
                        .unwrap();
                    game.storage_buffer_write_range(buffer, 0, &snapshot)
                        .unwrap();
                    let target = game
                        .create_render_target(
                            &mod_api::RenderTargetDescriptor::new([4, 4])
                                .color_target(mod_api::RenderTargetFormat::Rgba8Unorm),
                        )
                        .unwrap();
                    (buffer, target)
                });

                // Submit a real frame to copy the initial contents and start mapping the ticket.
                // Queue a different write afterwards so it still has to survive the reload.
                probe.buffer.set(buffer).unwrap();
                assert!(game.render_frame().unwrap());
                let ticket = *probe.ticket.get().expect("pre-reload readback ticket");
                as_mod("api-only", || {
                    game.storage_buffer_write_range(buffer, 0, &written)
                })
                .unwrap();

                super::model_baking_completed_tests::reload(game);

                // The handles the mod kept before the reload still resolve.
                assert_eq!(
                    as_mod("api-only", || game.storage_buffer_size(buffer)),
                    Ok(16)
                );
                assert_eq!(
                    as_mod("api-only", || game.render_target_size(target)),
                    Ok([4, 4])
                );

                // The write queued before the reload lands in the first frame of the new renderer.
                assert!(
                    game.render_with(|renderer, frame| renderer.render(frame, None))
                        .unwrap()
                );
                let source = game
                    .mod_gpu()
                    .unwrap()
                    .resolve_mod_storage_buffer(Some("api-only"), buffer)
                    .unwrap();
                assert_eq!(read_buffer(game, &source, 16), written);
                // The blocking device poll in read_buffer also completes the earlier map. This
                // ticket returns the old bytes once, not the new contents of the live buffer.
                assert_eq!(
                    as_mod("api-only", || game.readback_poll(ticket)),
                    Ok(Some(snapshot.to_vec()))
                );

                // The target takes an offscreen pass, and the colour it was cleared to is in it.
                let mut renderer = game.renderer.take().unwrap();
                renderer
                    .execute_mod_offscreen_pass(
                        Some("api-only"),
                        &mod_api::OffscreenPass::new(target).clear_color_0([0.0, 1.0, 0.0, 1.0]),
                        &[],
                        &[],
                        &[],
                        &[],
                        &[],
                    )
                    .unwrap();
                game.renderer = Some(renderer);
                assert_target_color(game, "api-only", target, GREEN);

                as_mod("api-only", || {
                    game.storage_buffer_release(buffer).unwrap();
                    game.render_target_release(target).unwrap();
                });
            });
        });
    });
}

fn assert_target_color(
    game: &Game<'_>,
    owner: &'static str,
    target: mod_api::RenderTargetRef,
    expected: [u8; 4],
) {
    let (_, view, _) = game
        .mod_gpu()
        .unwrap()
        .resolve_mod_render_target_color(Some(owner), target, 0)
        .unwrap();
    let renderer = game.renderer.as_ref().unwrap();
    let staging = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("reload witness target readback"),
        size: 256 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        view.texture().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
    );
    renderer.queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |result| result.unwrap());
    renderer
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    let mapped = staging.slice(..).get_mapped_range().unwrap();
    for row in 0..4 {
        assert_eq!(
            mapped[row * 256..][..16],
            expected.repeat(4),
            "row {row} of the target"
        );
    }
}

/// The rebuilt renderer draws a registered GLSL pipeline into a target made before F3+T.
#[test]
#[ignore = "daily"]
fn a_mod_pipeline_draws_into_its_pre_reload_render_target() {
    use crate::game::native_entity_refs::tests::{run_fresh_cases, with_client_game};
    use mod_api::__private::game::RegistrationContextNew;
    use sunrise_client::gfx::mod_pipelines::{PipelineDraw, PipelineDrawSource, PipelineVertex};

    const TEST: &str = "game::native_dynamic_textures_tests::a_mod_pipeline_draws_into_its_pre_reload_render_target";
    const OWNER: &str = "reload_probe";
    const PIPELINE: &str = "reload_probe:draw";
    if run_fresh_cases(TEST, "SUNRISE_MOD_RELOAD_DRAW_CHILD", &["draw"]) {
        return;
    }

    struct DrawProbe;
    #[mod_api::__subscriptions]
    impl Hooks for DrawProbe {
        fn register_render_pipelines(
            &self,
            _: &mod_api::RegistrationContext,
            event: &mut mod_api::RegisterRenderPipelinesEvent<'_>,
        ) {
            event.register(
                mod_api::RenderPipeline::new(
                    Identifier::parse(PIPELINE).unwrap(),
                    Identifier::parse("reload_probe:core/draw").unwrap(),
                    mod_api::PipelineBlend::Opaque,
                    mod_api::WorldDepth::ThroughWalls,
                )
                .depth_stencil(None)
                .topology(mod_api::PrimitiveTopology::Triangles),
            );
        }
    }

    // The child's selected pack supplies the GLSL to the reload worker, not just to this thread.
    let pack = std::path::Path::new("resourcepacks/reload-draw");
    let core = pack.join("assets/reload_probe/shaders/core");
    std::fs::create_dir_all(&core).unwrap();
    std::fs::write(
        pack.join("pack.mcmeta"),
        r#"{"pack":{"description":"reload draw witness","pack_format":97,"min_format":[97,0],"max_format":[97,1]}}"#,
    )
    .unwrap();
    std::fs::write(
        core.join("draw.vsh"),
        "#version 330\nin vec3 Position;\nin vec2 UV0;\nin vec4 Color;\n\
         void main() { gl_Position = vec4(Position, 1.0); }\n",
    )
    .unwrap();
    std::fs::write(
        core.join("draw.fsh"),
        "#version 330\nout vec4 fragColor;\n\
         void main() { fragColor = vec4(1.0, 0.0, 0.0, 1.0); }\n",
    )
    .unwrap();

    let _language =
        sunrise_client::lang::isolate_publication(sunrise_client::lang::Language::of("en_us", []));
    let mods = vec![ModEntry::new(OWNER, Box::new(DrawProbe))];
    with_mods(mods.into(), || {
        with_client_game(|game| {
            let _event_loop = attach_renderer(game);
            let mut pipelines = Vec::new();
            Game::native_register_render_pipelines(
                &mod_api::RegistrationContext::new(),
                &mut pipelines,
                &mut Vec::new(),
                &mut Vec::new(),
            );
            assert_eq!(pipelines.len(), 1);
            sunrise_client_render::mod_pipelines::register(pipelines, &game.vanilla_root())
                .unwrap();
            let target = as_mod(OWNER, || {
                game.create_render_target(
                    &mod_api::RenderTargetDescriptor::new([4, 4])
                        .color_target(mod_api::RenderTargetFormat::Rgba8Unorm),
                )
            })
            .unwrap();
            let generation = game.pack.render.generation;
            game.settings.resource_packs = vec!["file/reload-draw".into()];
            super::model_baking_completed_tests::reload(game);
            assert_eq!(game.settings.resource_packs, ["file/reload-draw"]);
            assert_ne!(game.pack.render.generation, generation);

            // Resolve the new pipeline, but keep the original target handle. The triangle
            // covers every pixel; the green clear cannot satisfy the red readback assertion.
            let pipelines = &game.pack.render.mod_pipelines;
            let pipeline = pipelines
                .resolve(&Identifier::parse(PIPELINE).unwrap())
                .unwrap();
            let slot = pipelines.slot(pipeline).unwrap();
            let vertices =
                [[-1.0, -1.0, 0.5], [3.0, -1.0, 0.5], [-1.0, 3.0, 0.5]].map(|pos| PipelineVertex {
                    pos,
                    uv: [0.0; 2],
                    color: u32::MAX,
                });
            let bytes = bytemuck::cast_slice(&vertices);
            let draw = PipelineDraw {
                slot,
                stage: 0,
                modifier_stack: 0,
                draw: mod_api::MeshDraw::vertices(0..3),
                source: PipelineDrawSource::Transient {
                    vertex_ranges: vec![(0, 0..bytes.len() as u64)],
                    index_range: None,
                },
                bindings: None,
            };
            assert_eq!(
                game.renderer.as_mut().unwrap().execute_mod_offscreen_pass(
                    Some(OWNER),
                    &mod_api::OffscreenPass::new(target).clear_color_0([0.0, 1.0, 0.0, 1.0]),
                    &[draw],
                    bytes,
                    &[],
                    &[],
                    &[],
                ),
                Ok(())
            );
            assert_target_color(game, OWNER, target, RED);
            as_mod(OWNER, || game.render_target_release(target)).unwrap();
        });
    });
}
