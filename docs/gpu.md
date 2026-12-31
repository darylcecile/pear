# Draw with the GPU

Use a [Canvas](ui.md#level-3-draw-with-canvas) to draw in the same window as
your other views. Pear keeps the window, device and render pass. You supply
a WGSL function that returns a straight-alpha sRGB color for each pixel:

```pear
import std.ui as ui

view Light() {
  Canvas(width: 320, height: 180, decorative: true, draw: fn(mut p: ui.Painter) {
    p.uniform(0.6)
    p.shader("fn shade(uv: vec2f) -> vec4f { return vec4f(uv, frame.params.x, 1.0); }")
  })
}

try ui.run("Light", view { Light() })
```

The source is WGSL text, not a filename. Only run shaders you trust. The
host compiles them when it renders the canvas, not during `pear check`.
An invalid shader fails the draw with a diagnostic. A headless test needs
to call `ui.screenshot` to exercise the renderer.

## Animate a shader

Pass `animated: true` to `p.shader`. The host requests another frame after
presentation and updates `frame.time` in seconds without rebuilding the Pear
view. Static shaders see zero. `frame.resolution` is the canvas size in
physical pixels. `uv` runs from `(0, 0)` at the top left to `(1, 1)` at the
bottom right. Use `frame.resolution` to correct for aspect ratio.

Run [Tidal light](../examples/ui/gpu.pr) in a window, or write a still:

```sh
pear run examples/ui/gpu.pr
pear run examples/ui/gpu.pr -- waves.png
```

## Supply geometry and pixels

- `p.uniform(x, y, z, w)` sets `frame.params`, a `vec4f`. Omitted channels
  default to zero.
- `p.vertex(x, y, u, v)` appends a vertex. The first two values are fractions
  of the canvas, the last two are texture coordinates. Every three vertices
  form a triangle. Without vertices Pear draws the whole canvas.
- `p.texture(width, height, rgba)` supplies a row-major hex string, eight
  digits per pixel (`RRGGBBAA`). For example, `p.texture(1, 1, "ff0000ff")`
  supplies opaque red. Read it with `textureSample(image, image_sampler, uv)`.
  The default is white. The sampler filters linearly and clamps at the edges.

`p.shader` consumes those inputs. Set them again for the next draw.
`std.gpu` groups the same inputs as `Pipeline`, a list of `Vertex` values
and a `Texture`; call `gpu.draw(mut p, pipeline, vertices, texture)`.
The host owns the buffers and textures and reuses them for unchanged scenes.
They are not raw GPU handles.

Canvas text limits include shader source and texture hex. A frame may
contain up to 1,024 visible GPU draws and image layers totalling at most
33,554,432 pixels, subject to device limits.
For platform-specific drawing, see [native callbacks](native-gpu.md) and
the [experimental Windows host](windows-ui.md).
