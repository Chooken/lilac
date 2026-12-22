# Loading assets while frames go on

The shape of a game engine's loader, with nothing to install: worker
threads read and parse meshes, each with an arena for what it needs only on
the way, and send them through a channel to the main thread, which keeps
them by name and draws. A frame whose meshes are not all there yet leaves
in the middle of its render pass, and the pass still ends.

```powershell
cd examples/assets
lilac run
```

- `src/assets.lilac`: `Assets`, the workers and the table. Only the main
  thread touches the table, so a lookup takes no lock.
- `src/mesh.lilac`: the parser, which takes the arena as an `Allocator`.
- `src/frame.lilac`: a stand-in device, and a `RenderPass` that ends when
  it drops.
