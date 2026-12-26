//! The advancements screen: the game's own look over the whole window, with a zoom out, a drag
//! and a search in every tab (see `client`).
//!
//! The client can't list the advancements (the game keeps the tree to itself), so the server's
//! side of this mod sends it (see `server`): id, parent, frame, icon, texts and background. The
//! progress is the game's own copy on the client, and only what the game would show is drawn.
//! Without the tree (another server, single player) the game's own screen opens.

use mod_api::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub mod client;
pub mod server;
mod tree;

/// Client → server: `tree:<generation it has>`.
pub const ASK: &str = "serverkeys:adv_ask";
/// Server → client: the tree, in parts.
pub const TREE: &str = "serverkeys:adv_tree";

/// This mod's screen is the advancements now, not the perk map, the altar or the lab.
static SHOWN: AtomicBool = AtomicBool::new(false);

pub fn hide() {
    SHOWN.store(false, Ordering::Relaxed);
}

/// Whether the open screen is the advancements.
pub fn on(host: &dyn ClientHost) -> bool {
    SHOWN.load(Ordering::Relaxed) && host.mod_screen() == Some(crate::MOD_ID)
}

/// The game is opening its advancements screen: ours instead, when the server sent the tree.
pub fn take_over() -> bool {
    let ours = client::take_over();
    if ours {
        SHOWN.store(true, Ordering::Relaxed);
    }
    ours
}

/// When each player last asked: one answer a second at most.
static ASKED: Mutex<Vec<(u128, Instant)>> = Mutex::new(Vec::new());

struct Answer(u32);

impl PayloadWork for Answer {
    fn run(&self, cx: &mut dyn IPayloadContext) -> Result<(), String> {
        let Ok(host) = cx.server_host() else { return Ok(()) };
        let parts = server::answer(host, self.0);
        for p in parts {
            let _ = cx.reply(&PayloadId(TREE.to_owned()), PayloadBytes(p));
        }
        Ok(())
    }
}

pub struct FromClient;

impl IPayloadHandler for FromClient {
    fn handle(&self, payload: PayloadBytes, cx: &mut dyn IPayloadContext) -> Result<(), PayloadHandleError> {
        let Ok(player) = cx.player() else { return Ok(()) };
        let Some(has) = std::str::from_utf8(&payload.0).ok().and_then(|t| t.strip_prefix("tree:")).and_then(|g| g.parse::<u32>().ok())
        else {
            return Ok(());
        };
        {
            let mut asked = ASKED.lock().unwrap_or_else(|p| p.into_inner());
            let uuid = player.uuid();
            asked.retain(|(_, t)| t.elapsed().as_secs() < 60);
            if asked.iter().any(|(u, t)| *u == uuid && t.elapsed().as_millis() < 1000) {
                return Ok(());
            }
            asked.push((uuid, Instant::now()));
        }
        let _ = cx.enqueue_work(Arc::new(Answer(has)));
        Ok(())
    }
}

pub struct FromServer;

impl IPayloadHandler for FromServer {
    fn handle(&self, payload: PayloadBytes, _cx: &mut dyn IPayloadContext) -> Result<(), PayloadHandleError> {
        client::receive(&payload.0);
        Ok(())
    }
}
