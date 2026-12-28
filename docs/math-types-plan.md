# Vectors, matrices and shapes: `Standard.Math`

The plan for the roadmap's 16.5. It moves Waffle's vectors into `Standard` and
adds the types a game needs next: matrices, rotations, transforms and shapes. All
of it is built at once, so nothing is missing on the day it is needed.

**All of it is built** (2026-12-28; `docs/roadmap-done.md`, 16.5, says what came out
differently). The interface's rectangle in Waffle is `UI.Bounds`, not `Rect`, and the
guide keeps the vectors it had.

It replaces phase 9 of `docs/math-plan.md`. That had generic types,
`Vector3[Float32]`. These are plain ones: a beginner should write `Vector3`.

## What there is today

- Waffle has nine vector types (`src/Waffle/Math`, 984 lines): `Vector2`, `Vector3`
  and `Vector4`, each of `Float32`, `Int32` (`Vector2Int`) and `Uint32`
  (`Vector2Uint`). 292 files name them: 141 in Waffle, 99 in The Lost Grammar and 52
  in the guide.
- They have the operators, `dot`, `length` and `squared_length`, and nothing else.
  So the rest is written by hand where it is needed: a cross product, "the same
  direction, one long" twice (with different answers for a vector of nothing), and
  a smooth step three times, though `Float32.smooth_step` exists.
- There are two types named `Rect`. One is a corner and a size, the other two
  corners, and they disagree about whether the far edge is inside.
- `Vector3.zero() - v` stands in for `-v`, which has no hook.
- There is no matrix, rotation or camera anywhere.

## The types

All of them are in `Standard.Math`, one file each. A file that wants them writes
`using Standard.Math`.

| Group | Types |
|---|---|
| Vectors | `Vector2`, `Vector3`, `Vector4`, then `…Int` and `…Uint` of each |
| Matrices | `Matrix2`, `Matrix3`, `Matrix4` |
| Rotation | `Quaternion` |
| Transforms | `Transform2D`, `Transform3D` |
| Shapes | `Rect`, `RectInt`, `Circle`, `Bounds3D`, `Sphere`, `Ray2D`, `Ray3D`, `Plane`, `Frustum` |

And on the numbers themselves (`Float32`, `Float64`): `move_toward`, `wrap`,
`lerp_angle`, `approach`, and the easing curves.

### Rules for all of them

1. **`Float32` inside.** It is what graphics cards take. `Vector3` means that one,
   with no letter for it. (`Float` stays `Float64`; the name doesn't promise it.)
2. **Laid out as a C structure of their numbers**, in order, so a list of them goes to
   a graphics card or a C library as it is.
3. **Functions are named as the numbers' are.** What math writes as a function belongs
   to the type: `Vector3.dot(a, b)`, as `Float.sin(x)` does. What adjusts a value is a
   method: `a.lerp(b, 0.5)`, `v.abs()`, as `x.abs()` is.
4. **Constants, not functions, for fixed values:** `Vector2.ZERO`, `Matrix4.IDENTITY`,
   as `String.EMPTY` and `Int.MAX` are. This replaces Waffle's `zero()`.
5. **No `UP`, `DOWN` or `FORWARD`.** In Waffle y points down, elsewhere up. `X`, `Y` and
   `Z` are right for everyone.
6. **Nothing divides by zero in silence.** Where there may be no answer, the function
   can fail or says in its first line what it gives.
7. **Angles are radians.** `x.to_radians()` is there already.
8. **They know nothing of Waffle, SDL or any graphics card.**

## Vectors

What Waffle has, with the same names, plus:

- **Operators:** `-v`, and `%` for the whole-number ones. The copies for raw `@fbit32`
  numbers go: since 16.3, `v * 2.0` finds the `Float32` operator.
- **Constants:** `ZERO`, `ONE`, `X`, `Y`, `Z`, `W`.
- **Functions:** `dot`, `cross` (a number for `Vector2`, a vector for `Vector3`),
  `distance`, `squared_distance`, `angle_between`.
- **Methods:** `length`, `squared_length`, `normalized`, `normalized_or`, `lerp`,
  `move_toward`, `min`, `max`, `clamp`, `clamp_length`, `abs`, `floor`, `ceil`, `round`,
  `project_onto`, `reflect`, `largest`, `smallest`, `approximately_equals`.
- **`Vector2` only:** `rotated(angle)`, `perpendicular`, `angle`, `from_angle(angle)`.
- **Changing size:** `v.xy()`, `v.xyz()`, `v.with_z(z)`, `v.with_w(w)`.
- **Between number types:** `to_int_truncated`, `to_int_floor`, `to_float`, named as the
  numbers' own are.
- `==` and `hash`, so a `Vector2Int` can be a `Map`'s key. A `$"{v}"` writes
  `(1, 2.5)`.

`normalized()` of `ZERO` is `ZERO`. It never makes a NaN. Where that would be wrong,
`v.normalized_or(Vector3.Y)` says what to use instead. Those are the two things
Waffle's helpers do today.

## Matrices

- `matrix * vector`, and `parent * child`: the one on the right happens first. This is
  how math books and Slang's `mul(matrix, vector)` have it.
- Stored column by column. The fields are the columns, `x`, `y`, `z` and `w`, each a
  vector. `m.w.xyz()` is where a `Matrix4` moves things to.
- `IDENTITY`, `transposed`, `determinant`, `inverse` (which can fail),
  `transform_point`, `transform_direction`, `to_matrix3`, `to_matrix4`.
- `Matrix4` makes: `translation`, `scale`, `rotation`, `look_at`, `perspective` and
  `orthographic`.

**Which way the camera looks is in the name:** `perspective_right_handed`,
`perspective_left_handed`, and the same for `look_at`. Depth runs from 0 to 1, as
Direct3D, Metal, Vulkan and SDL have it. Give `near` and `far` the other way round for
reversed depth, which is more exact far away.

**Two traps to write in their docs.** In a shader's constant buffer, each column of a
`float3x3` takes 16 bytes, but a `Matrix3` packs them in 12. So it gets
`to_padded_columns()`, which gives three `Vector4`s. And Slang can read a matrix by
rows or by columns, by a setting. Waffle refuses matrices in shaders today ("write
matrices as float4 rows"), so nothing reads one the wrong way round until it is taught
to, in step 7.

## Rotations and transforms

- `Quaternion`: `IDENTITY`, `from_axis_angle`, `from_yaw_pitch_roll`, `between(a, b)`,
  `look_along(direction, up)`, `*`, `rotate(v)`, `inverse`, `slerp`, `angle_between`,
  `to_matrix3`, `to_axis_angle`, `to_yaw_pitch_roll`. `q * p` turns by `p` first, as with
  matrices. What makes a rotation makes one of length 1, and `normalized` takes the drift
  out after many products.
- `Transform2D` is a position and where its x and y axes point; `Transform3D` has three
  axes. `new(position, rotation, scale)` makes one, then `*`, `inverse`,
  `transform_point`, `transform_direction`, `lerp` and `to_matrix4`.

A transform keeps axes, not a rotation and a scale, because only axes can be combined
exactly: a turned child of an unevenly scaled parent is skewed, and a rotation and a
scale can't say so. Waffle's `Scene.Transform` found the same. `to_parts()` gives the
rotation and the scale back, and fails where there is a skew.

## Shapes

- `Rect` is two corners, `low` and `high`, with `size`, `center`, `from_size(low, size)`,
  `from_center`, `contains`, `overlaps`, `intersection` (which can fail), `union`,
  `grown(by)`, `clamp_point`. It says `low` and `high`, not `top` and `bottom`, for the
  same reason as rule 5.
- **`contains` takes the low edges in and leaves the high ones out**, so a point on the
  line between two rectangles is in exactly one. `RectInt` counts tiles the same way.
  Waffle's world `Rect` takes in all four, so its callers are looked at one by one.
- `Bounds3D` is the same in 3D. `Circle`, `Sphere`, `Plane` and `Frustum` have `contains`
  and `overlaps` where they make sense, and `Frustum.from_matrix(view_projection)` tells
  what a camera sees.
- `Ray2D` and `Ray3D` have `at(distance)`, and `hit` for each shape, which gives the
  distance or fails.

## Numbers

- `x.move_toward(target, step)`: never goes past it.
- `x.wrap(low, high)`: 370 degrees is 10.
- `a.lerp_angle(b, t)`: the short way round.
- `x.approach(target, speed, seconds)`: closes the gap smoothly, by the same amount
  at 30 frames a second as at 144.
- `Easing.quad_in(t)`, `quad_out`, `quad_in_out`, and the same for `cubic`, `sine`,
  `back`, `elastic` and `bounce`.
- `Random` gets `in_circle`, `on_circle`, `in_sphere`, `on_sphere` and `in_rect`.

## How it is made

- **Written by a script**, `scripts/math_types.py`, as `Standard.Simd` is: nine vectors
  and three matrices that differ in a number and a type. A test checks that the files
  are what the script writes. Rotations, transforms and shapes are written by hand.
- **Vectors go by value and are `=>`**, so they work in constants
  (`SPAWN: Vector2 => Vector2.new(10.0, 4.0) * 16.0`) and cost no call in Debug. A
  `Matrix4` is 64 bytes, so what takes one takes it `readonly`, and a product of two is no
  constant.
- **Plain numbers inside, not `Float32x4`.** A vector register needs `Vector3` to be 16
  bytes, which breaks rule 2. Inside a function that has enough to do (`Matrix4 *
  Matrix4`, `inverse`), the script may use `Simd`, if the benchmark says it is quicker.
  The results have to be the same bits either way.

## Steps

Each is one commit with its tests, docs and `docs/standard-changes.md`.

1. **Vectors** (M): the script, all nine, and `bench/math-types`.
2. **Numbers** (S): the methods above, easing, and `Random`'s.
3. **Matrices** (M).
4. **Rotations and transforms** (M).
5. **Shapes** (M).
6. **A page in the book** (S): a small moving thing, from `Vector2` to a `Transform2D`.
7. **The move** (M), once Waffle and The Lost Grammar are free:
   1. `Waffle.Math` becomes nine lines such as `Vector2: alias Math.Vector2`, and
      `convert.lilac` stays. Every file goes on working, since an alias is its type.
      (Tried in a small project: constants, functions and operators all go through.)
   2. The 245 uses of `Vector2.zero()` and `Vector3.zero()` become `ZERO`.
   3. `using Waffle.Math` becomes `using Standard.Math`, file by file or all at once.
      One file can't have both: the names would be ambiguous (`E029`).
   4. The hand-written helpers go, then the two `Rect`s, one at a time.
   5. Waffle's shader check learns matrices, when a shader wants one.
   6. The guide's chapters change with it, and its checker runs.

   The checks: every project builds, `tools/check.py` passes, and pictures taken
   before and after are the same.

## How it is tested

- **Against exact answers.** `tools/math-reference` works out `dot`, `cross`, `length`,
  matrix products and inverses in more digits, on made-up inputs, and each function has
  a stated error it must stay within.
- **By what must hold:** `m * m.inverse()` is the identity, `q.rotate(v)` keeps the
  length, a transform and its matrix agree, both hands of a camera mirror each other.
- **By layout:** sizes and offsets against the same structures in C, on every target.
- **As constants:** each `=>` in a global gives the bits it gives when run.
- **Every doc example compiles**, as in the rest of `Standard`.

A program that uses none of it should not compile more than 5% slower. `Simd` cost
8%, so this is measured after step 1, before the rest is added.

## Left out, and why

- **`Float64` vectors.** Useful for a very large world. They are one more line in the
  script, so they wait for a program that wants them.
- **Colours.** What a colour's numbers mean is up to the renderer, so they stay in
  Waffle, as `Vector4`s for now.
- **Bézier curves and noise.** Waffle's curves are shaped by how it draws them, and its
  noise by its shaders.
- **The Lost Grammar's own `Vector`** (`Simulation/vector.lilac`) is whole numbers on
  purpose, so a fight plays out the same everywhere. It stays.
- **Collisions beyond "does it touch, and where".** That is physics, a library of its
  own.

## To settle before step 1

Each has the answer the plan assumes. Say so if you want another.

1. **`Vector2.ZERO` in place of `Vector2.zero()`.** It matches the rest of `Standard`,
   and costs one search-and-replace in step 7.
2. **`Transform2D` and `Bounds3D`, but `Vector2` and `Matrix4`.** The vectors keep the
   names everybody knows. The others say `2D` or `3D`, as "Transform2" reads like a
   second version of something.
3. **`normalized()` of nothing gives nothing**, rather than being able to fail. Failing
   would be stricter, but every caller would have to write an `else`.
