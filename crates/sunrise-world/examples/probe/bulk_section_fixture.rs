// Feature chains against a resident multi-chunk region.
use crate::support::decoration_storage as storage;
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use storage::{Properties, State};
use sunrise_core::position::ChunkPos;
use sunrise_world::{
    heightmap::HeightmapType,
    registry::{BlockRegistry, BlockStateId},
    worldgen::{
        anchor::WorldGenerationContext,
        bulk_section::TerrainBulkAccess,
        feature_region::TerrainRegion,
        terrain::{PreLightChunkStage, TerrainChunk},
    },
};
fn n(v: &Value) -> i32 {
    v.as_i64().unwrap() as i32
}
fn fixture(
    f: &Value,
    registry: &BlockRegistry,
    states: &[State],
    out: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let minimum = n(&f["min"]);
    let height = n(&f["height"]);
    let mut chunks = Vec::new();
    for p in f["chunks"].as_array().unwrap() {
        let mut chunk = TerrainChunk::new(
            ChunkPos::new(n(&p[0]), n(&p[1])),
            minimum,
            height,
            registry,
            Properties(states),
        )?;
        chunk.set_generation_stage(PreLightChunkStage::Terrain);
        if f["prime"].as_bool().unwrap() {
            chunk.prime_heightmaps(&HeightmapType::ALL)?;
        }
        chunks.push(chunk);
    }
    let mut region = TerrainRegion::new(chunks, WorldGenerationContext::new(minimum, height, 0))?;
    let mut bulk = TerrainBulkAccess::new(&mut region)?;
    for op in f["ops"].as_array().unwrap() {
        if op[0].as_str() == Some("reset") {
            drop(bulk);
            bulk = TerrainBulkAccess::new(&mut region)?;
            writeln!(out, "reset")?;
            writeln!(out, "cache 0")?;
            continue;
        }
        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            match op[0].as_str().unwrap() {
                "height" => {
                    let kind = HeightmapType::ALL
                        .into_iter()
                        .find(|k| k.name() == op[1].as_str().unwrap())
                        .unwrap();
                    writeln!(out, "height {}", bulk.height(kind, n(&op[2]), n(&op[3]))?)?;
                }
                kind => {
                    let p = [n(&op[1]), n(&op[2]), n(&op[3])];
                    match kind {
                        "get" => writeln!(out, "get {}", bulk.block(p)?.0)?,
                        "world" => writeln!(out, "world {}", bulk.world_block(p)?.0)?,
                        "has" => writeln!(out, "has {}", bulk.has_section(p)?)?,
                        "set" => match bulk.set_block(p, BlockStateId(n(&op[4]) as u32))? {
                            Some(old) => writeln!(out, "set {}", old.0)?,
                            None => writeln!(out, "set none")?,
                        },
                        _ => panic!("unknown operation"),
                    }
                }
            }
            Ok(())
        })();
        if result.is_err() {
            writeln!(out, "error")?;
        }
        writeln!(out, "cache {}", bulk.acquired_section_count())?;
    }
    drop(bulk);
    for chunk in region.chunks() {
        writeln!(out, "chunk {} {}", chunk.position().x, chunk.position().z)?;
        for kind in HeightmapType::ALL {
            if let Some(map) = chunk.heightmap(kind) {
                writeln!(out, "map {}", kind.name())?;
                for word in map.raw_data() {
                    writeln!(out, "{word:x}")?;
                }
            } else {
                writeln!(out, "missing {}", kind.name())?;
            }
        }
        for i in 0..height / 16 {
            writeln!(out, "section {i}")?;
            for index in 0..4096 {
                writeln!(out, "{}", chunk.section(i as usize).unwrap().get(index)?.0)?;
            }
        }
    }
    Ok(())
}
pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arg = crate::args().nth(1).expect("private fixture directory");
    let dir = Path::new(&arg);
    let (registry, states) = storage::load(dir)?;
    let mut out = io::BufWriter::new(fs::File::create(dir.join("rust.txt"))?);
    for line in fs::read_to_string(dir.join("inputs.txt"))?.lines() {
        fixture(&serde_json::from_str(line)?, &registry, &states, &mut out)?;
    }
    out.flush()?;
    Ok(())
}
