//! What the parser says of each thing it read, for whoever wants all of a file
//! as a tree (`lilac-tree`): the compiler itself never asks for it.

/// Makes the list of variants and their names from the declaration.
macro_rules! named {
    ($(#[$doc:meta])* $name:ident { $($(#[$inner:meta])* $variant:ident,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        #[repr(u8)]
        pub enum $name { $($(#[$inner])* $variant,)* }

        impl $name {
            /// Each with its name, in the order of their numbers.
            pub const ALL: &'static [(Self, &'static str)] =
                &[$((Self::$variant, stringify!($variant)),)*];
        }
    };
}

named! {
    /// What a node is. `libraries/Lilac` has the same list in the same order.
    NodeKind {
        /// All of a file.
        File,
        /// What could not be read.
        Error,

        /// `using A.B as Name`.
        Using,
        /// `private { … }`.
        Private,
        /// `test "name" { … }`.
        Test,
        /// A function or a hook, also an `extern` one.
        Function,
        /// `Name: structure { … }`.
        Structure,
        /// `Name: either { … }`.
        Either,
        /// `Name: alias Type`.
        Alias,
        /// `NAME: Type => value`.
        Constant,
        /// `name: Type = value` outside of functions.
        Global,
        /// A field of a structure.
        Field,
        /// A variant of an `either`.
        Variant,

        /// The `{ … }` of a function, an `if`, an arm: statements.
        Block,
        /// The `{ … }` of a `private`, and of an `if` or an arm outside of functions.
        Items,
        /// The `{ … }` of a type.
        Members,
        /// The `{ … }` of a `match`.
        Arms,

        /// A name with its type: a parameter, an out, a capture, a variable.
        Slot,
        /// `T` or `N: Int` in the brackets of a declaration.
        Generic,
        /// One arm of a `match`.
        Arm,
        /// What an arm is for: `.Some`, `Shape.Square`, `3`.
        Pattern,

        /// `name: Type = value`, and with several slots.
        Variable,
        /// `target = value`, `target += value`.
        Assign,
        /// `if condition { … } else …`.
        If,
        /// `loop …`.
        Loop,
        /// `match value { … } else …`.
        Match,
        /// A call that may fail, and what then: `… = f() else { … }`.
        Guard,
        /// `return`.
        Return,
        /// `fail`.
        Fail,
        /// `break`.
        Break,
        /// `continue`.
        Continue,

        /// A name that is declared or used, `self`, or `@name`. After `using`, a path.
        Name,
        /// A number.
        Number,
        /// `"text"`.
        Text,
        /// `'a'`.
        Character,
        /// `$"text {value}"`.
        Format,
        /// `{value}` in one.
        Hole,
        /// `(value)`.
        Group,
        /// `value.name`.
        Member,
        /// `.name`.
        Tag,
        /// `callee(…)`.
        Call,
        /// `name[Type]`, with no call after it.
        Instance,
        /// `Type { … }`.
        Build,
        /// `name = value` in one.
        FieldValue,
        /// `left + right`, `left and right`.
        Binary,
        /// `value as Type`.
        Cast,
        /// `-value`.
        Negate,
        /// `not value`.
        Not,
        /// `ref value`.
        Reference,
        /// `if condition then value else other`.
        IfValue,
        /// `match` where a value is.
        MatchValue,
        /// A function without a name.
        Closure,
        /// A type, with its `ref`.
        Type,
    }
}

named! {
    /// What a node is to the one it is in.
    Part {
        /// One of several, or nothing with a name of its own.
        Item,
        /// Its name.
        Name,
        /// Its type; of an `either`, the tag's.
        Type,
        /// What it is set to, tests, or works on.
        Value,
        /// What an `if` asks.
        Condition,
        /// What belongs to it: a block, members, arms, the value behind a `=>` or `then`.
        Body,
        /// What is behind its `else`.
        Else,
        /// A name behind `->`.
        Capture,
        /// A name behind `else ->`.
        ElseCapture,
        /// One of a function's parameters.
        Parameter,
        /// One of a function's outs.
        Out,
        /// One of a function's outs when it fails.
        Failure,
        /// One of a declaration's parameters in brackets.
        GenericParameter,
        /// One of the types or values in brackets.
        GenericArgument,
        /// One of a call's arguments.
        Argument,
        /// What is called.
        Callee,
        /// What is before the `.`.
        Owner,
        /// What an operator has on its left.
        Left,
        /// What an operator has on its right.
        Right,
        /// What is assigned to.
        Target,
        /// What an arm is for.
        Pattern,
        /// What an `@array` holds.
        Element,
        /// How many of them.
        Length,
        /// The name behind `as`.
        Alias,
    }
}

/// A thing the parser read: which of the tokens it was given (comments are none), and
/// what it is. One is inside another when its tokens are; of two with the same tokens
/// the later one in the list is around the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParsedNode {
    /// What it is.
    pub kind: NodeKind,
    /// What it is to the one around it.
    pub part: Part,
    /// Its first token.
    pub first: u32,
    /// The token behind its last one.
    pub end: u32,
    /// Whether a mistake was reported in it that is in none of the nodes inside of it.
    pub has_mistake: bool,
}
