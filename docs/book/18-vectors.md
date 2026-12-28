# 18. Vectors and movement

Games, drawings and simulations are full of places, directions and sizes. A place on a
screen is two numbers, and moving it means doing the same sum twice. `Standard.Math` has
types for such numbers, so that you write the sum once.

This chapter makes a ball bounce, then puts an arm together. It draws nothing: it prints
where things are, which is all a game does before it draws them.

## A place is a `Vector2`

A `Vector2` is two numbers, `x` and `y`. The operators work on both at once:

```lilac
using Standard
using Standard.Io
using Standard.Math

main: function () nothing {
    position: Vector2 = Vector2.new(3.0, 4.0)
    velocity: Vector2 = Vector2.new(10.0, 0.0)

    position += velocity * 0.5
    print_line($"now at {position}")

    distance: Float32 = Vector2.distance(position, Vector2.ZERO)
    print_line($"{distance.fixed(2)} away from where it all began")
}
```

```text
now at (8, 4)
8.94 away from where it all began
```

`velocity * 0.5` is how far it gets in half a second. `Vector2.ZERO` is a constant, as are
`ONE`, `X` and `Y`.

Two kinds of functions come with it, as with numbers. What math writes as a function
belongs to the type, such as `Vector2.distance(a, b)` and `Vector2.dot(a, b)`. What adjusts
one vector is a method: `v.normalized()` keeps the direction and makes it one long, and
`v.rotated(angle)` turns it.

There is a `Vector3` for space and a `Vector4` for graphics. `Vector2Int` is two whole
numbers, such as a tile of a map, and may be the key of a `Map`.

## A ball that bounces

A ball falls, and turns back up when it meets the floor. Each step moves it by what
its velocity says, and gravity changes the velocity:

```lilac
using Standard
using Standard.Io
using Standard.Math

GRAVITY: Vector2 => Vector2.new(0.0, -10.0)
STEP: Float32 => 0.25

Ball: structure {
    position: Vector2
    velocity: Vector2

    move: function (self, seconds: Float32) nothing {
        self.velocity += GRAVITY * seconds
        self.position += self.velocity * seconds

        if self.position.y < 0.0 {
            self.position.y = 0.0
            self.velocity = self.velocity.reflect(Vector2.Y) * 0.8
        }
    }
}

main: function () nothing {
    ball: Ball = Ball { position = Vector2.new(0.0, 2.0) velocity = Vector2.X * 4.0 }

    step: Int = 0
    loop if step < 6 {
        ball.move(STEP)
        print_line($"{ball.position}")
        step += 1
    }
}
```

```text
(1, 1.375)
(2, 0.125)
(3, 0)
(3.8, 0.875)
(4.6, 1.125)
(5.4, 0.75)
```

`reflect` bounces a vector off a surface. It takes the direction straight out of that
surface, which for a floor is `Vector2.Y`.

Here `y` goes up. On many screens it goes down. The vectors don't mind: which way is up is
for your program to say, so there is no `Vector2.UP`.

## Following something smoothly

A camera that sits on the player shakes with every step. It looks better a little behind.
`approach` closes the gap quickly at first, then ever slower:

```lilac
using Standard
using Standard.Io
using Standard.Math

main: function () nothing {
    player: Vector2 = Vector2.new(100.0, 0.0)
    camera: Vector2 = Vector2.ZERO

    frame: Int = 0
    loop if frame < 4 {
        camera = camera.approach(player, 5.0, 0.1)
        print_line($"{camera.x.fixed(1)}")
        frame += 1
    }
}
```

```text
39.3
63.2
77.7
86.5
```

The last number is how long the frame took. With it the camera gets as far in a second at 30
frames as at 144, so the game feels the same on every computer.

Numbers have `approach` too. They also have `move_toward`, which goes at one speed and stops at
the end, and `lerp_angle`, which turns the short way round. For a movement with a start and an
end, such as a window that opens, `Easing` has curves: `Easing.back_out(t)` goes a little too far
and settles.

## Things made of parts

A `Transform2D` says where something is, how it is turned and how large it is. Its use
shows when one thing is part of another. `body * arm` is the arm where the body has it:

```lilac
using Standard
using Standard.Io
using Standard.Math

HALF_TURN: Float32 => Float32.PI

main: function () nothing {
    body: Transform2D = Transform2D.new(Vector2.new(10.0, 0.0), 0.0, Vector2.ONE)
    arm: Transform2D = Transform2D.new(Vector2.new(0.0, 5.0), 0.0, Vector2.ONE)
    fingertip: Vector2 = Vector2.new(3.0, 0.0)

    print_line($"{(body * arm).transform_point(fingertip).round()}")

    // The body turns around, and the arm goes with it.
    body = Transform2D.new(body.position, HALF_TURN, Vector2.ONE)
    print_line($"{(body * arm).transform_point(fingertip).round()}")
}
```

```text
(13, 5)
(7, -5)
```

The fingertip's own place never changed: it is 3 along the arm. The transforms say where that
is in the world. Read the product from the right: a point is first moved as the arm says, then
as the body says.

Angles are in radians: half a turn is `Float32.PI`. `x.to_radians()` makes them from degrees.

## Is it a hit?

A `Rect` is a rectangle and a `Circle` a circle. Both tell what is in them and what they
touch. A `Ray2D` is a shot: it tells how far it gets.

```lilac
using Standard
using Standard.Io
using Standard.Math

main: function () nothing {
    wall: Rect = Rect.from_size(Vector2.new(20.0, 0.0), Vector2.new(5.0, 30.0))
    shot: Ray2D = Ray2D.new(Vector2.new(0.0, 10.0), Vector2.X)

    if shot.hit_rect(wall) -> distance: Float32 {
        print_line($"a hit at {shot.at(distance)}")
    } else {
        print_line("a miss")
    }

    print_line($"{wall.contains(Vector2.new(20.0, 10.0))} {wall.contains(Vector2.new(25.0, 10.0))}")
}
```

```text
a hit at (20, 10)
true false
```

A rectangle has its low sides but not its high ones. So where two of them meet, a point on
the line is in one of them, never in both.

## In space

The same types exist in 3D: `Vector3`, `Transform3D`, `Bounds3D`, `Sphere` and `Ray3D`. Turning
is the hard part there, since an angle is not enough. A `Quaternion` is a turn around some axis:

```lilac
using Standard
using Standard.Io
using Standard.Math

main: function () nothing {
    quarter: Quaternion = Quaternion.from_axis_angle(Vector3.Y, Float32.PI / 2.0)
    print_line($"{quarter.rotate(Vector3.Z).round()}")

    half: Quaternion = quarter * quarter
    print_line($"{half.rotate(Vector3.Z).round()}")
}
```

```text
(1, 0, 0)
(0, 0, -1)
```

`Matrix4` puts a 3D world on a flat screen, with a camera from `look_at_right_handed` and a lens
from `perspective_right_handed`. [STDLIB.md](../../STDLIB.md) lists the rest.

## Summary

- `Vector2` and `Vector3` do one sum for all their numbers: `position += velocity * seconds`.
- `approach` follows something at the same pace on every computer.
- `parent * part` puts a part where its parent has it.
- `Rect`, `Circle` and `Ray2D` tell what touches what.

The last chapter looks at what is under all of this:
[Under the hood](19-under-the-hood.md).
