# Server Keys

A native mod for [Horizon](https://playhorizon.dev) (Minecraft: Java Edition 26.4.1 in Rust), built against Horizon `fe2aeab` using only the mod API, so it fits later builds (checked on Nightly 2026-12-24, `ee172b7`), mod API 0.2. Mod id: `serverkeys`, version 0.14.7.

One client mod for the keys and screens of server-side mods on a Horizon server (made for the Hub server's progression, global storage and other mods).

- **Keys:** every server action is a game key mapping in Options › Controls (Server keys). A press only tells the server which key was pressed; the server mod decides and checks everything.
- **Perk screen:** when the server sends its perk tree, it is drawn as a night sky of constellations; a click on a star asks the server to buy that perk, and the server answers with the new tree.
- **Advancements screen (new in 0.14.7):** on a server that runs this mod it stands in for the game's advancements screen, in the game's own look: the wheel zooms, a drag moves the map, a field searches every tab. Its labels are in Ukrainian.
- **Storage terminal** and other panels drawn for server mods that ask for them.

**Works only on a server that runs the matching server mods.** On any other server its channels stay silent (they are declared optional, so vanilla clients and clients without it still join).

## What it does and doesn't do
- **Network:** no connections of its own. It talks only to the server you are playing on, over the game's own connection, on the channels `serverkeys:action`, `serverkeys:tree`, `serverkeys:adv_ask`, `serverkeys:adv_tree` and the panel channels it declares.
- **Files:** none besides the game's own key bindings and mod settings.
- No telemetry, no downloads, nothing started.

MIT licensed.

## Layout

- `mod/`: the package's source. `cargo horizon-mod build` in `mod/` makes `target/horizon-mod/serverkeys.hmod`, byte for byte the file in the release.

## Install

From the release page: put `serverkeys-0.14.7.hmod` in your instance's `horizon-native-mods` folder, enable it in `horizon-mods.txt` (`mod.serverkeys:true`) and build with the Horizon Launcher:

```sh
horizon-launcher native-build --instance <instance> --version nightly-2026-12-24-ee172b7 --trust-native-code
```

Native mods run unsandboxed, with your account's permissions: read the source first.

## Build

```sh
cd mod
horizon-launcher native-lock .   # only if Cargo.lock is missing
cargo horizon-mod build
```

## Licence

MIT, see `LICENSE`.
