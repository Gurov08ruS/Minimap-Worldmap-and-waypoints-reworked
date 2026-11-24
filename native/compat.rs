// SPDX-License-Identifier: GPL-3.0-only
// Adapter to the published SDK. Chunk payloads remain shared immutable Arcs.
use super::Game;
use horizon_client::{chunk::Chunk, hud::HudBatch};
use horizon_world::registry::BlockStateId;
use std::{ops::Range, sync::Arc};

use ::minimap_worldmap_waypoints_reworked as entry;
use entry::runtime as rt;

pub struct ClientState {
    pub world: Option<String>,
    pub gui_size: [f32; 2],
}

/// Keep existing cache keys for friend-invite worlds. The SDK intentionally
/// returns a redacted display label, which must never key persistent terrain.
pub(super) fn legacy_friend_world(game: &Game<'_>) -> Option<String> {
    if game.integrated.is_some() {
        return None;
    }
    let remote = game.remote.as_ref().filter(|remote| remote.logged_in)?;
    let address = &remote.session.address;
    if !address.starts_with(horizon_client::net::FRIEND) {
        return None;
    }
    rt::waypoint_world(false, address)
}
pub struct BiomeId(pub u16);
pub struct Snapshot {
    origin: [i32; 2],
    width: usize,
    chunks: Vec<Option<Arc<Chunk>>>,
    height: Range<i32>,
    air: BlockStateId,
}
impl Snapshot {
    pub(super) fn saved(chunk: Chunk, height: Range<i32>, air: BlockStateId) -> Self {
        Self {
            origin: [chunk.x, chunk.z],
            width: 1,
            chunks: vec![Some(Arc::new(chunk))],
            height,
            air,
        }
    }

    fn chunk(&self, x: i32, z: i32) -> Option<&Chunk> {
        let dx = i64::from(x >> 4) - i64::from(self.origin[0]);
        let dz = i64::from(z >> 4) - i64::from(self.origin[1]);
        if !(0..self.width as i64).contains(&dx) || dz < 0 {
            return None;
        }
        let index = usize::try_from(dz * self.width as i64 + dx).ok()?;
        self.chunks.get(index)?.as_deref()
    }
    pub fn height(&self) -> Range<i32> {
        self.height.clone()
    }
    pub fn block(&self, [x, y, z]: [i32; 3]) -> BlockStateId {
        if !self.height.contains(&y) {
            return self.air;
        }
        self.chunk(x, z)
            .map_or(self.air, |c| c.block(x & 15, y, z & 15))
    }
    pub fn biome(&self, [x, y, z]: [i32; 3]) -> Option<BiomeId> {
        self.chunk(x, z)
            .map(|c| BiomeId(c.biome(x, y.clamp(self.height.start, self.height.end - 1), z)))
    }
    pub fn section_top(&self, [x, z]: [i32; 2]) -> i32 {
        self.chunk(x, z).map_or(self.height.start, |c| {
            c.sections
                .iter()
                .rposition(|s| !s.is_uniform(self.air.0))
                .map_or(self.height.start, |s| c.min_y() + (s as i32 + 1) * 16)
        })
    }
}
pub trait MapAccess {
    fn map_client_state(&self) -> Option<ClientState>;
    fn map_chunks(&self, from: [i32; 2], to: [i32; 2]) -> Result<Snapshot, String>;
    fn map_text_width(&self, text: &str) -> f32;
    fn map_text(&self, batch: &mut HudBatch, text: &str, at: [f32; 2], color: u32, shadow: bool);
    fn map_sprite(&self, batch: &mut HudBatch, name: &str, src: [f32; 4], dst: [f32; 4]) -> bool;
    fn map_light(&self, pos: [i32; 3]) -> (u8, u8);
    fn map_on(&self, id: &str) -> bool;
}
impl MapAccess for Game<'_> {
    fn map_client_state(&self) -> Option<ClientState> {
        if !self.native_window() {
            return None;
        }
        let (w, h) = self.gui_size();
        let world = entry::world_identity(self).or_else(|| legacy_friend_world(self));
        Some(ClientState {
            world,
            gui_size: [w, h],
        })
    }
    fn map_chunks(&self, from: [i32; 2], to: [i32; 2]) -> Result<Snapshot, String> {
        let lo = [from[0].min(to[0]), from[1].min(to[1])];
        let hi = [from[0].max(to[0]), from[1].max(to[1])];
        let count = (i64::from(hi[0]) - i64::from(lo[0]) + 1)
            .saturating_mul(i64::from(hi[1]) - i64::from(lo[1]) + 1);
        if count > 9 {
            return Err("map snapshot exceeds its 3x3 neighbourhood".into());
        }
        let mut chunks = Vec::with_capacity(count as usize);
        for z in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                chunks.push(self.world.chunks.get(&(x, z)).cloned());
            }
        }
        Ok(Snapshot {
            origin: lo,
            width: (i64::from(hi[0]) - i64::from(lo[0]) + 1) as usize,
            chunks,
            height: self.world.shape.min_y..self.world.shape.max_y(),
            air: self.world.air,
        })
    }
    fn map_text_width(&self, text: &str) -> f32 {
        HudBatch::text_width(&self.gui.atlas, text)
    }
    fn map_text(&self, batch: &mut HudBatch, text: &str, at: [f32; 2], color: u32, shadow: bool) {
        self.native_text(
            batch,
            text,
            at,
            if color >> 24 == 0 {
                color | 0xff000000
            } else {
                color
            },
            shadow,
        );
    }
    fn map_sprite(&self, batch: &mut HudBatch, name: &str, src: [f32; 4], dst: [f32; 4]) -> bool {
        self.native_sprite(batch, name, src, dst, None)
    }
    fn map_light(&self, [x, y, z]: [i32; 3]) -> (u8, u8) {
        if !self.world.loaded(x, z) {
            return (0, 0);
        }
        let light = self.world.light(x, y, z);
        (light & 15, light >> 4)
    }
    fn map_on(&self, id: &str) -> bool {
        let host: &dyn mod_api::ClientHost = self;
        host.on(id)
    }
}

// The public setting hooks cannot refresh an open Options page or show
// a mod-owned screen from the title menu.
pub fn apply_options_requests(game: &mut Game<'_>) {
    if !game.native_window() {
        return;
    }
    if entry::take_refresh_options()
        && game.screen == super::Screen::Options
        && let Some(index) = game
            .settings
            .mods
            .installed
            .iter()
            .position(|mod_row| mod_row.id == rt::MOD_ID)
    {
        game.native_settings_refresh(index);
    }
    if entry::take_open_caches() {
        super::reworked_maps::open_cache_manager(game);
    }
}
