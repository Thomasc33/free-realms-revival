# Ruffle's wgpu renderer, on our wgpu

A copy of `render/wgpu` from <https://github.com/ruffle-rs/ruffle> at `a2040c9aea45a91f73cfef708bf5f8a9b74446a4`
(MIT or Apache-2.0, see `LICENSE.md`). Upstream is on wgpu 30 and a texture cannot cross wgpu versions, so it could not
draw into the client's frame. Changes:

- built against wgpu 31: `submit` returns an `Option`, `DeviceDescriptor` has `default_queue`;
- `wgpu-profiler` has no release for wgpu 31: `src/scope.rs` stands in for it;
- Stage3D (`context3d`) and Pixel Bender are removed. Only ActionScript 3 can reach them, and no movie in the game uses it.
- `src/slices.rs` is ours: shapes under a `DefineScalingGrid` stretch by their grid (used in `backend.rs`, `mesh.rs` and
  `surface/commands.rs`).

When upstream moves to our wgpu version, delete this folder and depend on `ruffle_render_wgpu` from the same revision.
