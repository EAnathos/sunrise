# Synced attachments in living mob renderers

`EntityRenderer::submit` for a living mob now receives the client's synced `Holder::Entity` data as a frozen `EntityRenderAttachments` snapshot, like a general entity renderer. This is captured before submission, at vanilla `EntityRenderer.createRenderState` and NeoForge `RenderStateExtensions.onUpdateEntityRenderState`'s boundary. An existing mob preview reads the mob's synced fields; a mob made for a preview gets an empty snapshot. Living layers, pose hooks, players and other renderer routes are unchanged.

No migration is required. Read `state.attachments.as_ref()` and then `snapshot.get(&key)` with the existing synced `AttachmentKey`.
