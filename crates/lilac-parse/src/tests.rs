use super::*;
use lilac_ast::{BinOp, FStrPart, FuncBody, MatchPattern, PatternLiteral, Stmt, TypeShape};
use lilac_error::Diags;
use lilac_lex::Lexer;
use lilac_span::SourceMap;

fn parse(src: &str) -> (Program, Diags, SourceMap) {
    let mut sm = SourceMap::new();
    let file = sm.add_file("test.lilac", src);
    let (tokens, lex_errors) = Lexer::lex_all(src, file);
    let mut diags = Diags::new();
    for error in lex_errors {
        diags.emit(error);
    }
    let mut parser = Parser::new(tokens, file);
    let program = parser.parse_program(&mut diags);
    (program, diags, sm)
}

#[test]
fn hello_parses_cleanly() {
    let src = "main: function () nothing {\n    value: @bit32 = 0x1\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors());
    assert_eq!(program.items.len(), 1);
}

#[test]
fn missing_value_is_e001() {
    let (_, diags, _) = parse("main: function () nothing {\n    value: @bit32 =\n}\n");
    assert!(diags.has_errors());
    assert!(diags.diagnostics().iter().any(|d| d.code == "E001"));
}

#[test]
fn generics_and_calls_parse() {
    let src = "gen_function[T]: function (in: T) out: T {\n    out = in\n}\n\nmain: function () nothing {\n    out: @bit32 = gen_function[@bit32](0x1)\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors());
    assert_eq!(program.items.len(), 2);
}

#[test]
fn array_types_and_values_parse() {
    let src = "Grid: structure {
rows: @array(@array(@bit16, 3), 0x2)
}

sum: function (values: ref @array(@bit32, 4)) nothing {
copy: @array(@bit32, 4) = @array(@bit32, 4) {}
}
";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected a structure");
    };
    let ItemKind::Field { ty } = &members[0].kind else {
        panic!("expected a field");
    };
    let TypeShape::Array { element, len, .. } = &ty.shape else {
        panic!("expected an array, got {ty:?}");
    };
    assert!(matches!(&**len, Expr::Number(text, _) if text == "0x2"));
    let TypeShape::Array { element, len, .. } = &element.shape else {
        panic!("expected an inner array, got {element:?}");
    };
    assert!(matches!(&**len, Expr::Number(text, _) if text == "3"));
    assert_eq!(element.name(), Some("@bit16"));
    let ItemKind::Func(func) = &program.items[1].kind else {
        panic!("expected a function");
    };
    assert!(func.params[0].ty.is_ref);
    assert!(matches!(func.params[0].ty.shape, TypeShape::Array { .. }));
}

#[test]
fn array_value_needs_braces() {
    let (_, diags, _) = parse(
        "main: function () nothing {
a: @bit8 = @array(@bit8, 2)
}
",
    );
    assert!(diags.has_errors());
    let (_, diags, _) = parse(
        "main: function () nothing {
a: @array(@bit8) {}
}
",
    );
    assert!(diags.has_errors());
}

#[test]
fn recovery_reports_each_broken_item() {
    let src = "broken1: function ( nothing {}\nbroken2: structure {\n";
    let (_, diags, _) = parse(src);
    assert!(diags.diagnostics().len() >= 2);
}

#[test]
fn item_error_recovery() {
    let src = "ok: function () nothing {\n}\nbad: function (\n";
    let mut sm = SourceMap::new();
    let file = sm.add_file("test.lilac", src);
    let (tokens, lex_errors) = Lexer::lex_all(src, file);
    let mut diags = Diags::new();
    for error in lex_errors {
        diags.emit(error);
    }
    let mut parser = Parser::new(tokens, file);
    let program = parser.parse_program(&mut diags);
    assert_eq!(program.items.len(), 2, "one good item plus one error item");
    assert!(
        matches!(program.items[0].kind, ItemKind::Func(_)),
        "the good item survives: {:?}",
        program.items[0].kind
    );
    assert!(
        matches!(program.items[1].kind, ItemKind::Error { .. }),
        "the broken item recovers into `ItemKind::Error`: {:?}",
        program.items[1].kind
    );
    assert!(
        matches!(program.items[1].kind, ItemKind::Error { function: true })
            && program.items[1].name == "bad",
        "it keeps the header it read"
    );
    assert!(parser.had_errors(), "a failed construct is recorded");
    let parse_diag = diags
        .diagnostics()
        .iter()
        .find(|d| d.code == "E001")
        .expect("the broken item still reports E001");
    assert_eq!(
        &*parse_diag.msg, "unterminated parameter list; add a closing `)`",
        "same message as today"
    );
}

#[test]
fn object_field_parses() {
    let src = "Object: structure {\n    member: @bit8\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    assert_eq!(program.items.len(), 1);
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected structure, got {:?}", program.items[0].kind);
    };
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].name, "member");
    let ItemKind::Field { ty } = &members[0].kind else {
        panic!("expected field, got {:?}", members[0].kind);
    };
    assert_eq!(ty.head(), "@bit8");
    assert!(!ty.is_ref);
}

fn sole_let_type(src: &str) -> (Type, SourceMap) {
    let (program, diags, sm) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Let { ty, .. } = &block.stmts[0] else {
        panic!("expected let, got {:?}", block.stmts[0]);
    };
    ((**ty).clone(), sm)
}

#[test]
fn type_name_span() {
    let cases = [
        (
            "main: function () nothing {\n    x: @bit32 = 0x1\n}\n",
            "@bit32",
        ),
        (
            "main: function () nothing {\n    x: ref @bit32 = y\n}\n",
            "@bit32",
        ),
        (
            "main: function () nothing {\n    x: GenObj[@bit32] = y\n}\n",
            "GenObj",
        ),
    ];
    for (src, name) in cases {
        let (ty, sm) = sole_let_type(src);
        assert_eq!(ty.head(), name, "type name in {src:?}");
        let lo = u32::try_from(src.find(name).expect("name present in source"))
            .expect("offset fits in u32");
        let hi = lo + u32::try_from(name.len()).expect("name length fits in u32");
        assert_eq!(ty.name_span.lo.0, lo, "lo for {name}");
        assert_eq!(ty.name_span.hi.0, hi, "hi for {name}");
        assert_eq!(sm.span_text(ty.name_span), Some(name), "text for {name}");
    }
}

#[test]
fn tag_literal_parses() {
    let src = "main: function () nothing {\n    number: Number = .One\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    assert_eq!(program.items.len(), 1);
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Let { value, .. } = &block.stmts[0] else {
        panic!("expected let, got {:?}", block.stmts[0]);
    };
    let Expr::Tag(tag, _) = value else {
        panic!("expected tag literal, got {value:?}");
    };
    assert_eq!(tag, "One");
}

#[test]
fn bare_top_level_decl_is_a_zeroed_global() {
    let (file, diags, _) = parse("x: @bit8\n");
    assert!(!diags.has_errors(), "{diags:?}");
    assert!(matches!(
        file.items[0].kind,
        ItemKind::Global { value: None, .. }
    ));
}

#[test]
fn and_or_parse_as_binop() {
    let src =
        "main: function () nothing {\n    x: @bit8 = 0x0 and 0x1\n    y: @bit8 = 0x1 or x\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Let {
        value: and_value, ..
    } = &block.stmts[0]
    else {
        panic!("expected let, got {:?}", block.stmts[0]);
    };
    let Expr::BinOp { op: and_op, .. } = and_value else {
        panic!("expected binop, got {and_value:?}");
    };
    assert_eq!(*and_op, BinOp::And);
    let Stmt::Let {
        value: or_value, ..
    } = &block.stmts[1]
    else {
        panic!("expected let, got {:?}", block.stmts[1]);
    };
    let Expr::BinOp { op: or_op, .. } = or_value else {
        panic!("expected binop, got {or_value:?}");
    };
    assert_eq!(*or_op, BinOp::Or);
}

#[test]
fn match_byte_arms_parse() {
    let src = "main: function () nothing {\n    match 0x0 {\n        0x0 => {}\n        0x1 => {}\n    }\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Match { arms, .. } = &block.stmts[0] else {
        panic!("expected match, got {:?}", block.stmts[0]);
    };
    assert_eq!(arms.len(), 2);
    let MatchPattern::Literal {
        literal: PatternLiteral::Number(first),
        ..
    } = &arms[0].pattern
    else {
        panic!("expected const pattern, got {:?}", arms[0].pattern);
    };
    assert_eq!(first, "0x0");
}

#[test]
fn multilet_parses() {
    let src =
        "main: function () nothing {\n    condition: @bit32, result: @bit32 = get_multi()\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::MultiLet { bindings, .. } = &block.stmts[0] else {
        panic!("expected multilet, got {:?}", block.stmts[0]);
    };
    assert_eq!(bindings.len(), 2);
    assert_eq!(bindings[0].name, "condition");
    assert_eq!(bindings[1].name, "result");
}

#[test]
fn values_without_names_are_listed() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: List[Int] { 1, b, c(2), }\n    d: Int = Foo { x }\n    e: Foo { x = 1 }\n    f: Foo {}\n}\n",
    );
    let counts: Vec<Option<usize>> = stmts
        .iter()
        .map(|stmt| match stmt {
            Stmt::Let { value, .. } => match value {
                Expr::Listed { values, .. } => Some(values.len()),
                Expr::StructLit { .. } => None,
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(counts, [Some(3), Some(1), None, None]);
}

#[test]
fn declaration_shorthands_desugar() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: Object {\n        member = 0x1\n    }\n    b: Box[@bit8] { value = 0x1 }\n    c: Object.create(0x1, 0x2)\n    d: Box[@bit8].create(0x1)\n    e: A.Pair.make[@bit8](0x1)\n    f: Object(0x1)\n}\n",
    );
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert!(
        matches!(value, Expr::StructLit { ty, fields, .. } if ty.head() == "Object" && fields.len() == 1)
    );
    let Stmt::Let { value, .. } = &stmts[1] else {
        panic!("{:?}", stmts[1]);
    };
    assert!(matches!(value, Expr::StructLit { ty, .. } if ty.args().len() == 1));
    // The segment before `(` is the function; the rest is the type.
    let Stmt::Let { ty, value, .. } = &stmts[2] else {
        panic!("{:?}", stmts[2]);
    };
    assert_eq!(ty.head(), "Object");
    assert!(
        matches!(value, Expr::Construct { function, args, .. } if function == "create" && args.len() == 2),
        "{value:?}"
    );
    let Stmt::Let { ty, value, .. } = &stmts[3] else {
        panic!("{:?}", stmts[3]);
    };
    assert_eq!((ty.head(), ty.args().len()), ("Box", 1));
    assert!(
        matches!(value, Expr::Construct { function, generic_args, .. } if function == "create" && generic_args.is_empty()),
        "{value:?}"
    );
    let Stmt::Let { ty, value, .. } = &stmts[4] else {
        panic!("{:?}", stmts[4]);
    };
    assert_eq!((ty.head(), ty.args().len()), ("A.Pair", 0));
    assert!(
        matches!(value, Expr::Construct { function, generic_args, .. } if function == "make" && generic_args.len() == 1),
        "{value:?}"
    );
    // `Type(args)` stays a call of the type, which typeck rejects.
    let Stmt::Let { value, .. } = &stmts[5] else {
        panic!("{:?}", stmts[5]);
    };
    assert!(
        matches!(value, Expr::Call { callee, .. } if matches!(callee.as_ref(), Expr::Ident(name, _) if name == "Object"))
    );
}

#[test]
fn generic_type_in_value_position() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: Box[@bit8] = Box[@bit8] { value = 0x1 }\n    b: Box[@bit8] = Box[@bit8].make(0x1)\n    c: ref @bit8 = CAllocator.create[@bit8]()\n}\n",
    );
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert!(
        matches!(value, Expr::StructLit { ty, .. } if ty.head() == "Box" && ty.args().len() == 1)
    );
    let Stmt::Let { value, .. } = &stmts[1] else {
        panic!("{:?}", stmts[1]);
    };
    let Expr::Call { callee, .. } = value else {
        panic!("{value:?}");
    };
    let Expr::Member { obj, field, .. } = callee.as_ref() else {
        panic!("{callee:?}");
    };
    assert_eq!(field, "make");
    assert!(matches!(obj.as_ref(), Expr::TypeApp(ty) if ty.head() == "Box"));
    let Stmt::Let { value, .. } = &stmts[2] else {
        panic!("{:?}", stmts[2]);
    };
    assert!(matches!(value, Expr::Call { generic_args, .. } if generic_args.len() == 1));
}

#[test]
fn function_types_parse_as_operands() {
    let stmts = main_stmts(
        "main: function () nothing {
    a: @bit8 = @has_method(T, next, function (ref T) T else nothing)
    b: @bit8 = @is_same(ref function () nothing, T)
}
",
    );
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    let Expr::Call { args, .. } = value else {
        panic!("{value:?}");
    };
    let Expr::TypeApp(ty) = &args[2] else {
        panic!("{:?}", args[2]);
    };
    let TypeShape::Function(func) = &ty.shape else {
        panic!("{ty:?}");
    };
    assert!(!ty.is_ref);
    assert_eq!(func.failures.as_ref().map(Vec::len), Some(0));
    let Stmt::Let { value, .. } = &stmts[1] else {
        panic!("{:?}", stmts[1]);
    };
    let Expr::Call { args, .. } = value else {
        panic!("{value:?}");
    };
    assert!(
        matches!(&args[0], Expr::RefOf { value, .. } if matches!(value.as_ref(), Expr::TypeApp(_)))
    );
}

#[test]
fn generic_function_instances_parse() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: T = ref id[@bit8]\n    b: T = ref Box[@bit8].convert[@bit32]\n    c: T = Box[@bit8].convert[@bit32]\n}\n",
    );
    let value = |at: usize| {
        let Stmt::Let { value, .. } = &stmts[at] else {
            panic!("{:?}", stmts[at]);
        };
        value
    };
    // A plain path's instance is a `TypeApp`, resolved in typeck.
    let Expr::RefOf { value: a, .. } = value(0) else {
        panic!("{:?}", value(0));
    };
    assert!(matches!(a.as_ref(), Expr::TypeApp(ty) if ty.head() == "id" && ty.args().len() == 1));
    // Past a type's arguments it is an `Instance`, under `ref` or not.
    let Expr::RefOf { value: b, span } = value(1) else {
        panic!("{:?}", value(1));
    };
    let Expr::Instance {
        callee,
        generic_args,
        span: instance,
    } = b.as_ref()
    else {
        panic!("{b:?}");
    };
    assert!(matches!(callee.as_ref(), Expr::Member { field, .. } if field == "convert"));
    assert_eq!(generic_args.len(), 1);
    assert_eq!(instance.hi, span.hi);
    assert!(matches!(value(2), Expr::Instance { .. }));
}

#[test]
fn continue_is_a_statement() {
    let stmts =
        main_stmts("main: function () nothing {\n    loop if x { continue } else continue\n}\n");
    let Stmt::Loop { body, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    let Stmt::If {
        then,
        els: Some(els),
        ..
    } = body.as_ref()
    else {
        panic!("{body:?}");
    };
    assert!(matches!(then.stmts[..], [Stmt::Continue { .. }]));
    assert!(matches!(els.as_ref(), Stmt::Continue { .. }));
}

#[test]
fn extern_link_name_and_variadic() {
    let (program, diags, _) = parse(
        "open: extern \"open\" function (path: ref @bit8, flags: @bit32, ...) fd: @bit32\nwrite: extern function (fd: @bit32) nothing\n",
    );
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Func(open) = &program.items[0].kind else {
        panic!("{:?}", program.items[0].kind);
    };
    assert_eq!(open.link_name.as_deref(), Some("open"));
    assert!(open.variadic);
    assert_eq!(open.params.len(), 2);
    let ItemKind::Func(write) = &program.items[1].kind else {
        panic!("{:?}", program.items[1].kind);
    };
    assert_eq!(write.link_name, None);
    assert!(!write.variadic);
}

#[test]
fn ellipsis_needs_an_extern_and_the_last_slot() {
    let (_, diags, _) = parse("f: function (a: @bit32, ...) nothing {}\n");
    assert!(diags.has_errors());
    let (_, diags, _) = parse("f: extern function (..., a: @bit32) nothing\n");
    assert!(diags.has_errors());
}

#[test]
fn builtin_type_names_take_dotted_segments() {
    let stmts =
        main_stmts("main: function () nothing {\n    os: @builtin.Os = @builtin.Target.os\n}\n");
    let Stmt::Let { ty, value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert_eq!(ty.head(), "@builtin.Os");
    assert!(matches!(value, Expr::Member { field, .. } if field == "os"));
}

#[test]
fn type_paths_and_path_literals() {
    let stmts = main_stmts(
        "main: function () nothing {
a: A.B.Box[@bit8] = A.B.Box[@bit8] {}
b: Outer.Inner = Outer.Inner { x = 0x1 }
c: @bit8 = A.Box[@bit8].make()
}
",
    );
    let Stmt::Let { ty, value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert_eq!(ty.head(), "A.B.Box");
    assert_eq!(ty.args().len(), 1);
    assert!(
        matches!(value, Expr::StructLit { ty, .. } if ty.head() == "A.B.Box" && ty.args().len() == 1),
        "{value:?}"
    );
    let Stmt::Let { ty, value, .. } = &stmts[1] else {
        panic!("{:?}", stmts[1]);
    };
    assert_eq!(ty.head(), "Outer.Inner");
    assert!(
        matches!(value, Expr::StructLit { ty, .. } if ty.head() == "Outer.Inner"),
        "{value:?}"
    );
    let Stmt::Let { value, .. } = &stmts[2] else {
        panic!("{:?}", stmts[2]);
    };
    let Expr::Call { callee, .. } = value else {
        panic!("{value:?}");
    };
    assert!(
        matches!(callee.as_ref(), Expr::Member { obj, .. } if matches!(obj.as_ref(), Expr::TypeApp(ty) if ty.head() == "A.Box")),
        "{callee:?}"
    );
}

#[test]
fn path_patterns_split_off_the_tag() {
    let stmts = main_stmts(
        "main: function () nothing {
match m {
    A.Mode.On -> v: Outer.Inner => {}
    .Off => {}
    Opt[@bit8].Some => {}
}
}
",
    );
    let Stmt::Match { arms, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert!(
        matches!(&arms[0].pattern, MatchPattern::Tag { qualifier: Some(q), name , .. } if q.head() == "A.Mode" && name == "On"),
        "{:?}",
        arms[0].pattern
    );
    assert!(
        matches!(&arms[1].pattern, MatchPattern::Tag { qualifier: None, name , .. } if name == "Off"),
        "{:?}",
        arms[1].pattern
    );
    assert!(
        matches!(&arms[2].pattern, MatchPattern::Tag { qualifier: Some(q), name , .. } if q.head() == "Opt" && name == "Some"),
        "{:?}",
        arms[2].pattern
    );
}

#[test]
fn enum_bodies_parse_nested_types() {
    // Parsed so the resolver can reject them (`E036`).
    let (program, diags, _) = parse(
        "Status: either {
Idle
Busy: Job
Job: structure {
    id: @bit32
}
Kind: either { A, B }
}
",
    );
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Enum {
        variants, members, ..
    } = &program.items[0].kind
    else {
        panic!("{:?}", program.items[0]);
    };
    assert_eq!(variants.len(), 2);
    let names: Vec<&str> = members.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["Job", "Kind"]);
}

#[test]
fn loop_and_else_take_statements() {
    let stmts = main_stmts(
        "main: function () nothing {\n    loop if x { x = 0x0 } else break\n    if a { } else if b { } else { }\n    loop { }\n    { y: @bit8 = 0x1 }\n}\n",
    );
    let Stmt::Loop { body, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    let Stmt::If { els: Some(els), .. } = body.as_ref() else {
        panic!("{body:?}");
    };
    assert!(matches!(els.as_ref(), Stmt::Break { .. }));
    let Stmt::If { els: Some(els), .. } = &stmts[1] else {
        panic!("{:?}", stmts[1]);
    };
    assert!(matches!(els.as_ref(), Stmt::If { els: Some(_), .. }));
    assert!(
        matches!(&stmts[2], Stmt::Loop { body, .. } if matches!(body.as_ref(), Stmt::Block(_)))
    );
    assert!(matches!(&stmts[3], Stmt::Block(block) if block.stmts.len() == 1));
}

#[test]
fn if_value_uses_then() {
    let stmts = main_stmts("main: function () nothing {\n    v: @bit8 = if c then -x else .A\n}\n");
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    let Expr::IfValue { then, els, .. } = value else {
        panic!("{value:?}");
    };
    assert!(matches!(then.as_ref(), Expr::Call { .. }));
    assert!(matches!(els.as_ref(), Expr::Tag(name, _) if name == "A"));
}

#[test]
fn qualified_match_patterns() {
    let stmts = main_stmts(
        "main: function () nothing {\n    match v {\n        .A => return\n        Opt.Some -> x: @bit8 => return\n        Opt[@bit8].None => return\n    }\n}\n",
    );
    let Stmt::Match { arms, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert!(
        matches!(&arms[0].pattern, MatchPattern::Tag { qualifier: None, name , .. } if name == "A")
    );
    assert!(
        matches!(&arms[1].pattern, MatchPattern::Tag { qualifier: Some(q), name , .. } if q.head() == "Opt" && name == "Some")
    );
    assert!(
        matches!(&arms[2].pattern, MatchPattern::Tag { qualifier: Some(q), .. } if q.args().len() == 1)
    );
}

#[test]
fn enum_members_parse() {
    let (program, diags, _) = parse(
        "Opt[T]: either {\n    Some: T\n    None\n    Callback: ref function (x: @bit8) nothing\n    get: function (self) v: T {\n    }\n    @on_drop: function (self) nothing {}\n    map[U]: function (self) nothing {}\n    private {\n        helper: function () nothing => 0x0\n    }\n}\n",
    );
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    let ItemKind::Enum {
        variants, members, ..
    } = &program.items[0].kind
    else {
        panic!("{:?}", program.items[0].kind);
    };
    let names: Vec<_> = variants.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["Some", "None", "Callback"]);
    let names: Vec<_> = members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["get", "@on_drop", "map", ""]);
}

#[test]
fn hex_escape_is_one_byte() {
    let stmts = main_stmts("main: function () nothing {\n    s: @byte_buffer = \"\\xFFa\"\n}\n");
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("{:?}", stmts[0]);
    };
    assert!(matches!(value, Expr::Str(bytes, _) if bytes == &[0xFF, b'a']));
}

#[test]
fn relative_using_parses() {
    let (program, diags, _) = parse("using *.Heap.Pool\n");
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    assert!(matches!(
        &program.items[0].kind,
        ItemKind::Using { path, relative: true, alias: None, segments }
            if path == "Heap.Pool"
                && segments.iter().map(|s| (s.lo.0, s.hi.0)).eq([(8, 12), (13, 17)])
    ));
}

#[test]
fn using_alias_parses() {
    let (program, diags, _) = parse("using Standard.Math as Math\nusing *.Heap as H\n");
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    assert!(matches!(
        &program.items[0].kind,
        ItemKind::Using { path, relative: false, alias: Some((alias, _)), .. }
            if path == "Standard.Math" && alias == "Math"
    ));
    assert!(matches!(
        &program.items[1].kind,
        ItemKind::Using { path, relative: true, alias: Some((alias, _)), .. }
            if path == "Heap" && alias == "H"
    ));
}

#[test]
fn structlit_equals_form_parses() {
    let src = "main: function () nothing {\n    variable: Object = Object {\n        member = 0x1\n    }\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Let { value, .. } = &block.stmts[0] else {
        panic!("expected let, got {:?}", block.stmts[0]);
    };
    let Expr::StructLit { ty, fields, .. } = value else {
        panic!("expected structure literal, got {value:?}");
    };
    assert_eq!(ty.head(), "Object");
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].name, "member");
}

/// Whether it may go without one is the type checker's to say (`E095`).
#[test]
fn match_value_without_else_parses() {
    let stmts = main_stmts(
        "main: function () nothing {\n    variable: @bit32 = match 0x0 {\n        0x1 => 0x1\n    }\n    return\n}\n",
    );
    assert!(matches!(
        &stmts[0],
        Stmt::Let { value: Expr::MatchValue { arms, els: None, .. }, .. } if arms.len() == 1
    ));
    assert!(matches!(&stmts[1], Stmt::Return { .. }));
}

#[test]
fn if_value_without_else_is_e001() {
    let src = "main: function () nothing {\n    conditional: @bit32 = if 0x0 0x0\n}\n";
    let (_, diags, _) = parse(src);
    assert!(diags.has_errors());
    assert!(diags.diagnostics().iter().any(|d| d.code == "E001"));
}

#[test]
fn func_type_position_parses() {
    let src = "main: function () nothing {\n    add: function (@bit32) @bit32 = addOne\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::Let { ty, .. } = &block.stmts[0] else {
        panic!("expected let, got {:?}", block.stmts[0]);
    };
    let TypeShape::Function(func) = &ty.shape else {
        panic!("expected function type, got {ty:?}");
    };
    assert_eq!(func.params.len(), 1);
    assert_eq!(func.params[0].name, "");
    assert_eq!(func.params[0].ty.head(), "@bit32");
    assert_eq!(func.returns.len(), 1);
}

/// `ref export function (…)` is a C function's reference in every slot: a
/// field, a parameter and a global.
#[test]
fn ref_export_function_types_parse() {
    let src = "Order: structure {\n    compare: ref export function (a: ref @bit32, b: ref @bit32) order: @bit32\n}\n\
sort: function (compare: ref export function (@bit32) @bit32) nothing {\n}\n\
handler: ref export function () nothing\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected a structure");
    };
    let ItemKind::Field { ty: field } = &members[0].kind else {
        panic!("expected a field");
    };
    let ItemKind::Func(sort) = &program.items[1].kind else {
        panic!("expected a function");
    };
    let ItemKind::Global { ty: global, .. } = &program.items[2].kind else {
        panic!("expected a global");
    };
    for (ty, params) in [(field, 2), (&sort.params[0].ty, 1), (global, 0)] {
        assert!(ty.is_ref, "{ty:?}");
        let TypeShape::Function(func) = &ty.shape else {
            panic!("expected a function type, got {ty:?}");
        };
        assert!(func.is_export, "{ty:?}");
        assert_eq!(func.params.len(), params);
    }
}

/// A function type's outs are `nothing`, one slot or a parenthesized list,
/// so one inside a slot list ends at its out and the list goes on.
#[test]
fn function_type_outs_end_at_one_slot() {
    let src = "apply: function (f: ref function (@bit32) @bit32, value: @bit32) out: @bit32 {\n}\n\
split: function (f: ref function (n: @bit32) (q: @bit32, r: @bit32), g: ref function () else nothing) nothing {\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Func(apply) = &program.items[0].kind else {
        panic!("expected a function");
    };
    let names: Vec<_> = apply.params.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["f", "value"]);
    let TypeShape::Function(f) = &apply.params[0].ty.shape else {
        panic!("{:?}", apply.params[0].ty);
    };
    assert_eq!(f.returns.len(), 1);
    let ItemKind::Func(split) = &program.items[1].kind else {
        panic!("expected a function");
    };
    assert_eq!(split.params.len(), 2);
    let TypeShape::Function(f) = &split.params[0].ty.shape else {
        panic!("{:?}", split.params[0].ty);
    };
    let outs: Vec<_> = f.returns.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(outs, ["q", "r"]);
    let TypeShape::Function(g) = &split.params[1].ty.shape else {
        panic!("{:?}", split.params[1].ty);
    };
    assert!(g.returns.is_empty());
    assert_eq!(g.failures.as_ref().map(Vec::len), Some(0));
}

/// `()` as a function type's outs is `nothing`, said once.
#[test]
fn empty_function_type_outs_is_e001() {
    let src = "run: function (f: ref function () ()) nothing {\n}\n";
    let (_, diags, _) = parse(src);
    let errors: Vec<_> = diags
        .diagnostics()
        .iter()
        .filter(|d| d.code == "E001")
        .collect();
    assert_eq!(errors.len(), 1, "{diags:?}");
    assert!(errors[0].msg.contains("is `nothing`"), "{diags:?}");
    let fix = errors[0].suggestions().next().expect("a fix");
    assert_eq!(
        (fix.span.lo.0, fix.span.hi.0, fix.replacement.as_str()),
        (34, 36, "nothing")
    );
}

/// `object` and `enum` are no longer keywords: a declaration spelled with
/// one is an error whose fix is the new keyword, and still parses whole.
#[test]
fn old_type_keywords_suggest_the_new_ones() {
    let src = "A: object {
    x: @bit8
}
B: enum {
    Some: A
    Inner: object {}
    None
}
";
    let (program, diags, _) = parse(src);
    let fixes: Vec<_> = diags
        .diagnostics()
        .iter()
        .map(|d| {
            assert_eq!(d.code, "E001", "{diags:?}");
            let fix = d.suggestions().next().expect("a fix");
            (fix.span.lo.0, fix.span.hi.0, fix.replacement.clone())
        })
        .collect();
    assert_eq!(
        fixes,
        vec![
            (3, 9, "structure".to_owned()),
            (30, 34, "either".to_owned()),
            (60, 66, "structure".to_owned()),
        ],
        "{diags:?}"
    );
    assert!(matches!(program.items[0].kind, ItemKind::Object { .. }));
    let ItemKind::Enum {
        variants, members, ..
    } = &program.items[1].kind
    else {
        panic!("expected an either");
    };
    assert_eq!((variants.len(), members.len()), (2, 1));
}

/// `object` and `enum` are ordinary names now.
#[test]
fn old_type_keywords_are_names() {
    let src = "main: function () nothing {
    object: @bit8 = 0x1
    enum: @bit8 = object
}
";
    let (_, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
}

/// Declarations keep unparenthesized outs, in a type's body too.
#[test]
fn declarations_keep_bare_outs() {
    let src =
        "Pair: either {\n    One\n    split: function (self) a: @bit8, b: @bit8 {\n    }\n}\n\
divide: function (n: @bit32) q: @bit32, r: @bit32 {\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Enum { members, .. } = &program.items[0].kind else {
        panic!("expected an either");
    };
    let ItemKind::Func(split) = &members[0].kind else {
        panic!("expected a method");
    };
    assert_eq!(split.returns.len(), 2);
    let ItemKind::Func(divide) = &program.items[1].kind else {
        panic!("expected a function");
    };
    assert_eq!(divide.returns.len(), 2);
}

/// A declaration may parenthesize its outs as a function type does, and
/// both spellings parse alike: success and failure outs, a method, an
/// `extern` and an `=>` body.
#[test]
fn declarations_may_parenthesize_outs() {
    let src =
        "Pair: either {\n    One\n    split: function (self) (a: @bit8, b: @bit8) {\n    }\n}\n\
divide: function (n: @bit32) (q: @bit32, r: @bit32) else (code: @bit32, why: @bit8) {\n}\n\
pair: extern function () (a: @bit32, b: @bit32)\n\
one: function () (a: @bit32) => 0x1\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Enum { members, .. } = &program.items[0].kind else {
        panic!("expected an either");
    };
    let ItemKind::Func(split) = &members[0].kind else {
        panic!("expected a method");
    };
    assert_eq!(split.returns.len(), 2);
    let funcs: Vec<_> = program.items[1..]
        .iter()
        .map(|item| match &item.kind {
            ItemKind::Func(decl) => decl,
            other => panic!("expected a function, got {other:?}"),
        })
        .collect();
    let names: Vec<_> = funcs[0].returns.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["q", "r"]);
    assert_eq!(funcs[0].failures.as_ref().map(Vec::len), Some(2));
    assert_eq!(funcs[1].returns.len(), 2);
    assert_eq!(funcs[2].returns.len(), 1);
}

/// `ref ref function` is still the double-reference error.
#[test]
fn ref_ref_function_is_e001() {
    let src = "main: function () nothing {\n    f: ref ref function () nothing\n}\n";
    let (_, diags, _) = parse(src);
    assert!(
        diags
            .diagnostics()
            .iter()
            .any(|d| d.code == "E001" && d.msg.contains("double references")),
        "{diags:?}"
    );
}

#[test]
fn enum_payloads_parse() {
    let src = "OptionalBit32: either {\n    Some: @bit32\n    None\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Enum { variants, .. } = &program.items[0].kind else {
        panic!("expected either, got {:?}", program.items[0].kind);
    };
    assert_eq!(variants.len(), 2);
    assert!(variants[0].payload.is_some());
    assert!(variants[1].payload.is_none());
}

#[test]
fn either_tag_type_and_numbers_parse() {
    let src = "Event: either(Uint32) {\n    QUIT = 0x100\n    KEY_UP\n    Data: @bit8 = -2\n    LETTER = 'a'\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Enum {
        variants, tag_type, ..
    } = &program.items[0].kind
    else {
        panic!("expected either, got {:?}", program.items[0].kind);
    };
    assert!(tag_type.is_some());
    assert_eq!(variants.len(), 4);
    assert!(matches!(variants[0].tag.as_deref(), Some(Expr::Number(text, _)) if text == "0x100"));
    assert!(variants[1].tag.is_none());
    assert!(variants[2].payload.is_some());
    assert!(matches!(
        variants[2].tag.as_deref(),
        Some(Expr::Call { .. })
    ));
    assert!(matches!(variants[3].tag.as_deref(), Some(Expr::Char(..))));
}

#[test]
fn either_without_tag_type_parses() {
    let src = "Plain: either {\n    A\n}\n";
    let (program, _, _) = parse(src);
    let ItemKind::Enum { tag_type, .. } = &program.items[0].kind else {
        panic!("expected either, got {:?}", program.items[0].kind);
    };
    assert!(tag_type.is_none());
}

#[test]
fn tagless_either_parses() {
    let src = "Event: tagless either {
    type: Uint32
    key: KeyEvent
}
tagless: either {
    A
}
";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Enum {
        variants, tagless, ..
    } = &program.items[0].kind
    else {
        panic!("expected either, got {:?}", program.items[0].kind);
    };
    assert!(*tagless);
    assert_eq!(variants.len(), 2);
    // `tagless` is a word only before `either`: here it is a name.
    assert_eq!(program.items[1].name, "tagless");
    assert!(matches!(
        &program.items[1].kind,
        ItemKind::Enum { tagless: false, .. }
    ));
}

#[test]
fn tagless_either_refuses_tags() {
    let src = "A: tagless either(@bit8) {
    x: @bit8
}
B: tagless either {
    x: @bit8 = 1
}
";
    let (program, diags, _) = parse(src);
    let messages: Vec<String> = diags
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.msg.to_string())
        .collect();
    assert_eq!(
        messages,
        [
            "a `tagless either` has no tag type",
            "a `tagless either` has no tag numbers",
        ]
    );
    // Both still declare their union, with no tag.
    assert_eq!(program.items.len(), 2);
    for item in &program.items {
        let ItemKind::Enum {
            tagless,
            tag_type,
            variants,
            ..
        } = &item.kind
        else {
            panic!("expected either, got {:?}", item.kind);
        };
        assert!(*tagless && tag_type.is_none() && variants[0].tag.is_none());
    }
}

#[test]
fn lowercase_ident_brace_is_not_structlit() {
    // `if x {` and `match number {` must not parse the trailing block
    // as a structure literal (structure literals name a `Type`).
    let src = "main: function () nothing {\n    x: @bit8 = 0x1\n    if x {\n    }\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    assert!(
        matches!(block.stmts[1], Stmt::If { .. }),
        "expected if statement, got {:?}",
        block.stmts[1]
    );
}

fn first_stmt(src: &str) -> (Option<Stmt>, Diags) {
    let (program, diags, _) = parse(src);
    let stmt = program.items.iter().find_map(|item| match &item.kind {
        ItemKind::Func(decl) => decl.body.as_ref().and_then(|body| match body {
            FuncBody::Block(block) => block.stmts.first().cloned(),
            FuncBody::Inline(_) => None,
        }),
        _ => None,
    });
    (stmt, diags)
}

#[test]
fn if_head_rejects_struct_literal() {
    // `if Foo {` is a condition plus a block, never a structure literal.
    let (stmt, diags) = first_stmt("main: function () nothing {\n    if Foo {\n    }\n}\n");
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let Some(Stmt::If { cond, .. }) = stmt else {
        panic!("expected if statement, got {stmt:?}");
    };
    assert!(
        matches!(&cond, Expr::Ident(name, _) if name == "Foo"),
        "got {cond:?}"
    );
}

#[test]
fn parenthesized_struct_literal_in_head() {
    // Parentheses reset the restriction: a structure literal works in `if`.
    let (stmt, diags) =
        first_stmt("main: function () nothing {\n    if (Foo { member = 0x1 }) {\n    }\n}\n");
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let Some(Stmt::If { cond, .. }) = stmt else {
        panic!("expected if statement, got {stmt:?}");
    };
    assert!(
        matches!(cond, Expr::StructLit { ref ty, .. } if ty.head() == "Foo"),
        "got {cond:?}"
    );
}

#[test]
fn lowercase_struct_literal_in_let() {
    // Case never decides: any identifier opens a structure literal outside
    // head position (the checker rejects unknown type names later).
    let (stmt, diags) = first_stmt(
        "Object: structure {\n    member: @bit8\n}\nmain: function () nothing {\n    v: Object = foo { member = 0x1 }\n}\n",
    );
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let Some(Stmt::Let { value, .. }) = stmt else {
        panic!("expected let statement, got {stmt:?}");
    };
    assert!(
        matches!(value, Expr::StructLit { ref ty, .. } if ty.head() == "foo"),
        "got {value:?}"
    );
}

#[test]
fn if_head_brace_always_opens_the_block() {
    // `if x { y = 0x1 }` is a condition and a block holding an assignment;
    // a structure literal in a head needs parentheses.
    let (stmt, diags) = first_stmt("main: function () nothing {\n    if x { y = 0x1 }\n}\n");
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let Some(Stmt::If { cond, then, .. }) = stmt else {
        panic!("expected if statement, got {stmt:?}");
    };
    assert!(matches!(&cond, Expr::Ident(name, _) if name == "x"));
    assert!(matches!(then.stmts[0], Stmt::Assign { .. }));
}

#[test]
fn match_scrutinee_rejects_struct_literal() {
    // `match Foo {` inspects `Foo`; the `{` opens the arm block.
    let (stmt, diags) = first_stmt(
        "main: function () nothing {\n    match Foo {\n        .One {\n        }\n    }\n}\n",
    );
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let Some(Stmt::Match { scrutinee, .. }) = stmt else {
        panic!("expected match statement, got {stmt:?}");
    };
    assert!(
        matches!(&scrutinee, Expr::Ident(name, _) if name == "Foo"),
        "got {scrutinee:?}"
    );
}

#[test]
fn private_block_parses_items() {
    let (program, diags, _) = parse("private {\n    helper: function () nothing {}\n}\n");
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Private { items } = &program.items[0].kind else {
        panic!("expected private block, got {:?}", program.items[0].kind);
    };
    assert_eq!(items.len(), 1);
    assert!(matches!(items[0].kind, ItemKind::Func(_)));
}

#[test]
fn private_block_inside_object_parses() {
    let src = "Object: structure {\n    private {\n        helper: function () nothing {}\n        secret: @bit8\n    }\n}\n";
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected structure, got {:?}", program.items[0].kind);
    };
    let ItemKind::Private { items } = &members[0].kind else {
        panic!("expected private block, got {:?}", members[0].kind);
    };
    assert_eq!(items.len(), 2);
}

#[test]
fn private_without_brace_is_e001() {
    let (_, diags, _) = parse("private helper: function () nothing {}\n");
    assert!(diags.has_errors());
    assert!(diags.diagnostics().iter().any(|d| d.code == "E001"));
}

#[test]
fn union_keyword_is_gone() {
    // Hard removal: `union` lexes as an identifier, so a union
    // declaration fails with a generic parse error.
    let (_, diags) = first_stmt(
        "Maybe: union {\n    Some: @bit8\n    None\n}\nmain: function () nothing {\n}\n",
    );
    assert!(diags.has_errors());
    assert!(
        diags.diagnostics().iter().any(|d| d.code == "E001"),
        "{:?}",
        diags.diagnostics()
    );
}

/// The statements of `main`'s block body, asserting a clean parse.
fn main_stmts(src: &str) -> Vec<Stmt> {
    let (program, diags, _) = parse(src);
    assert!(
        !diags.has_errors(),
        "unexpected errors: {:?}",
        diags.diagnostics()
    );
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    block.stmts.clone()
}

#[test]
fn as_cast_parses_postfix_left_associative() {
    let src = "main: function () nothing {\n\
        a: @bit8 = x as T\n\
        b: @bit8 = o.f as T\n\
        c: @bit8 = p + q as T\n\
        d: @bit8 = x as A as B\n\
        e: ref @bit8 = x as ref @bit8\n\
        g: @bit8 = f(x) as T\n\
        h: @bit8 = -x as T\n\
    }\n";
    let stmts = main_stmts(src);

    // `x as T` -> `Cast(Ident(x), T)`.
    let Stmt::Let { value, .. } = &stmts[0] else {
        panic!("expected let, got {:?}", stmts[0]);
    };
    let Expr::Cast(inner, ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    assert!(matches!(**inner, Expr::Ident(ref name, _) if name == "x"));
    assert_eq!(ty.head(), "T");
    assert!(!ty.is_ref);

    // `o.f as T` -> `Cast(Member(o, f), T)`.
    let Stmt::Let { value, .. } = &stmts[1] else {
        panic!("expected let, got {:?}", stmts[1]);
    };
    let Expr::Cast(inner, ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    let Expr::Member { obj, field, .. } = &**inner else {
        panic!("expected member, got {inner:?}");
    };
    assert!(matches!(**obj, Expr::Ident(ref name, _) if name == "o"));
    assert_eq!(field, "f");
    assert_eq!(ty.head(), "T");

    // `p + q as T` -> `Add(p, Cast(q, T))`: `as` is postfix and binds
    // tighter than `+`.
    let Stmt::Let { value, .. } = &stmts[2] else {
        panic!("expected let, got {:?}", stmts[2]);
    };
    let Expr::BinOp { lhs, op, rhs, .. } = value else {
        panic!("expected binop, got {value:?}");
    };
    assert_eq!(*op, BinOp::Add);
    assert!(matches!(**lhs, Expr::Ident(ref name, _) if name == "p"));
    let Expr::Cast(inner, ty, _) = &**rhs else {
        panic!("expected cast on the right, got {rhs:?}");
    };
    assert!(matches!(**inner, Expr::Ident(ref name, _) if name == "q"));
    assert_eq!(ty.head(), "T");

    // `x as A as B` -> `Cast(Cast(x, A), B)` (left-associative).
    let Stmt::Let { value, .. } = &stmts[3] else {
        panic!("expected let, got {:?}", stmts[3]);
    };
    let Expr::Cast(outer_inner, outer_ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    assert_eq!(outer_ty.head(), "B");
    let Expr::Cast(inner_inner, inner_ty, _) = &**outer_inner else {
        panic!("expected nested cast, got {outer_inner:?}");
    };
    assert_eq!(inner_ty.head(), "A");
    assert!(matches!(**inner_inner, Expr::Ident(ref name, _) if name == "x"));

    // `x as ref @bit8` parses a `ref` target type.
    let Stmt::Let { value, .. } = &stmts[4] else {
        panic!("expected let, got {:?}", stmts[4]);
    };
    let Expr::Cast(inner, ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    assert!(ty.is_ref);
    assert_eq!(ty.head(), "@bit8");
    assert!(matches!(**inner, Expr::Ident(ref name, _) if name == "x"));

    // `f(x) as T` -> `Cast(Call(f, [x]), T)`.
    let Stmt::Let { value, .. } = &stmts[5] else {
        panic!("expected let, got {:?}", stmts[5]);
    };
    let Expr::Cast(inner, ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    let Expr::Call { callee, args, .. } = &**inner else {
        panic!("expected call, got {inner:?}");
    };
    assert!(matches!(**callee, Expr::Ident(ref name, _) if name == "f"));
    assert_eq!(args.len(), 1);
    assert!(matches!(args[0], Expr::Ident(ref name, _) if name == "x"));
    assert_eq!(ty.head(), "T");

    // `-x as T` -> `Cast(@negate(x), T)`: `as` is looser than unary minus,
    // so the cast applies to the negated value.
    let Stmt::Let { value, .. } = &stmts[6] else {
        panic!("expected let, got {:?}", stmts[6]);
    };
    let Expr::Cast(inner, ty, _) = value else {
        panic!("expected cast, got {value:?}");
    };
    assert_eq!(ty.head(), "T");
    let Expr::Call { callee, args, .. } = &**inner else {
        panic!("expected negate call, got {inner:?}");
    };
    assert!(matches!(**callee, Expr::Ident(ref name, _) if name == "@negate"));
    assert_eq!(args.len(), 1);
    assert!(matches!(args[0], Expr::Ident(ref name, _) if name == "x"));
}

/// Parses `src` with [`Parser::parse_program`] directly, returning the
/// program, the parser's failure signal, and the diagnostics.
fn parse_with_status(src: &str) -> (Program, Diags, bool, SourceMap) {
    let mut sm = SourceMap::new();
    let file = sm.add_file("test.lilac", src);
    let (tokens, lex_errors) = Lexer::lex_all(src, file);
    let mut diags = Diags::new();
    for error in lex_errors {
        diags.emit(error);
    }
    let mut parser = Parser::new(tokens, file);
    let program = parser.parse_program(&mut diags);
    (program, diags, parser.had_errors(), sm)
}

#[test]
fn stmt_error_recovery() {
    // A function body whose initializer is missing: the enclosing function
    // survives and the broken statement becomes `Stmt::Error`.
    let src = "main: function () nothing {\n    x: @bit8 = \n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "a failed statement records the failure");
    assert_eq!(program.items.len(), 1, "the function item survives");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    assert!(
        block
            .stmts
            .iter()
            .any(|stmt| matches!(stmt, Stmt::Error { .. })),
        "the broken statement recovers into `Stmt::Error`: {:?}",
        block.stmts
    );
    assert!(
        diags.diagnostics().iter().any(|d| d.code == "E001"),
        "the syntax diagnostic is reported: {:?}",
        diags.diagnostics()
    );
}

#[test]
fn broken_type_annotation_recovers_to_poison() {
    // A statement with no type annotation: the poison `Type` (empty name)
    // lets the statement survive.
    let src = "main: function () nothing {\n    x: = 0x1\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "a failed type records the failure");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Some(Stmt::Let { ty, .. }) = block.stmts.first() else {
        panic!("the statement survives, got {:?}", block.stmts);
    };
    assert!(
        ty.is_error(),
        "a failed type is the error shape, got {ty:?}"
    );
    assert!(
        diags.diagnostics().iter().any(|d| d.code == "E001"),
        "the type diagnostic is reported: {:?}",
        diags.diagnostics()
    );
}

#[test]
fn recovery_keeps_sibling_statements() {
    // A good statement before a broken one is preserved.
    let src = "main: function () nothing {\n    y: @bit8 = 0x1\n    x: @bit8 = \n}\n";
    let (program, _diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors);
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    assert_eq!(block.stmts.len(), 2, "{:?}", block.stmts);
    assert!(
        matches!(&block.stmts[0], Stmt::Let { name, .. } if name == "y"),
        "the good sibling is parsed: {:?}",
        block.stmts[0]
    );
    assert!(
        matches!(block.stmts[1], Stmt::Error { .. }),
        "the broken statement is an error: {:?}",
        block.stmts[1]
    );
}

#[test]
fn call_arg_error_recovers_to_expr_error() {
    // A malformed call argument becomes an `Expr::Error` and the statement
    // (and call) survives.
    let src = "main: function () nothing {\n    f(, 0x1)\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "a failed expression records the failure");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Stmt::ExprStmt(Expr::Call { args, .. }) = &block.stmts[0] else {
        panic!("the call survives, got {:?}", block.stmts[0]);
    };
    assert!(
        args.iter().any(|arg| matches!(arg, Expr::Error { .. })),
        "the bad argument is an `Expr::Error`: {args:?}"
    );
    assert!(diags.diagnostics().iter().any(|d| d.code == "E001"));
}

#[test]
fn an_if_without_its_block_keeps_its_condition() {
    // Mid-edit, an `if` with no block (or an `if` value with no `then` or
    // `else`) keeps its condition, so it is checked and completes; one
    // error each, none more for a condition that already recovered.
    let src = "main: function () nothing {\n    if a.b\n    x = 0x1\n    if a.\n    \
               y: @bit8 = if a then b\n    z: @bit8 = if a\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors);
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    assert!(
        matches!(&block.stmts[0], Stmt::If { cond: Expr::Member { .. }, then, .. } if then.stmts.is_empty())
    );
    assert!(
        !matches!(&block.stmts[1], Stmt::Error { .. }),
        "{:?}",
        block.stmts[1]
    );
    assert!(
        matches!(&block.stmts[2], Stmt::If { .. }),
        "{:?}",
        block.stmts[2]
    );
    for stmt in &block.stmts[3..] {
        assert!(
            matches!(
                stmt,
                Stmt::Let {
                    value: Expr::IfValue { .. },
                    ..
                }
            ),
            "{stmt:?}"
        );
    }
    let messages: Vec<&str> = diags
        .diagnostics()
        .iter()
        .map(|diagnostic| &*diagnostic.msg)
        .collect();
    assert_eq!(
        messages,
        [
            "expected `{` after `if` condition, found `x`",
            "expected member name after `.`, found `y`",
            "expected `else` in `if` value, found `z`",
            "expected `then` in `if` value, found `}`",
        ]
    );
}

#[test]
fn recovered_failure_before_missing_close_is_single_diagnostic() {
    // A recovered type failure whose statement *survives* must not be
    // followed by a spurious "unterminated block": strict mode sees exactly
    // one E001. Before the recovery, the failed statement failed the whole
    // item, so there was a single diagnostic.
    let src = "main: function () nothing {\n    x: = 0x1\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "the type failure is recorded");
    assert!(
        matches!(
            program.items.first().map(|item| &item.kind),
            Some(ItemKind::Func(_))
        ),
        "the function survives: {:?}",
        program.items
    );
    let errors: Vec<_> = diags
        .diagnostics()
        .iter()
        .filter(|d| d.code == "E001")
        .collect();
    assert_eq!(errors.len(), 1, "exactly one E001: {errors:?}");
}

#[test]
fn malformed_initializer_recovers_to_expr_error() {
    // A *present-but-malformed* initializer survives as `Expr::Error`
    // (vs. a *missing* one, which stays `Stmt::Error`).
    let src = "main: function () nothing {\n    x: @bit8 = @\n}\n";
    let (program, _diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "the expression failure is recorded");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let Some(Stmt::Let { value, .. }) = block.stmts.first() else {
        panic!("the statement survives, got {:?}", block.stmts);
    };
    assert!(
        matches!(value, Expr::Error { .. }),
        "the malformed initializer is an `Expr::Error`: {value:?}"
    );
}

/// The E001 diagnostics in `diags`, for exact-count assertions.
fn e001(diags: &Diags) -> Vec<&lilac_error::Diagnostic> {
    diags
        .diagnostics()
        .iter()
        .filter(|d| d.code == "E001")
        .collect()
}

#[test]
fn malformed_call_keeps_following_item() {
    // A call argument failure must not consume the enclosing block's `}`
    // as the call's closing paren: exactly one E001 and the following item
    // survives (Critical 1).
    let src = "main: function () nothing { f(ref) }\nfoo: function () nothing {\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "the malformed call records the failure");
    assert_eq!(
        program.items.len(),
        2,
        "the item survives: {:?}",
        program.items
    );
    assert!(
        matches!(&program.items[1].kind, ItemKind::Func(_)),
        "the following item is intact: {:?}",
        program.items[1].kind
    );
    let errors = e001(&diags);
    assert_eq!(errors.len(), 1, "exactly one E001: {errors:?}");
}

#[test]
fn poison_type_before_non_eq_is_single_diagnostic() {
    // `x: ]` leaves `]` where the `=` is expected. The recovered type must
    // not cascade a second "expected `=`" diagnostic at the same span
    // (Critical 2).
    let src = "main: function () nothing {\n    x: ]\n}\n";
    let (_, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "the type failure is recorded");
    let errors = e001(&diags);
    assert_eq!(errors.len(), 1, "exactly one E001: {errors:?}");
}

#[test]
fn self_is_its_own_type_shape() {
    let src = "Box: structure {
    same: function (ref self, other: ref self) nothing {}
}
";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected a structure");
    };
    let ItemKind::Func(func) = &members[0].kind else {
        panic!("expected a method");
    };
    assert!(func.params.iter().all(|param| param.ty.is_self()));
    assert!(func.params[1].ty.is_ref);
}

#[test]
fn self_takes_no_generic_arguments() {
    let src = "Box: structure {
    same: function (ref self[@bit8]) nothing {}
}
";
    let (_, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors);
    let errors = e001(&diags);
    assert!(
        errors
            .iter()
            .any(|d| &*d.msg == "`self` takes no generic arguments"),
        "{errors:?}"
    );
}

#[test]
fn broken_statement_keeps_parenthesized_sibling() {
    // A broken statement must not skip past a following `(`-led statement:
    // the sibling survives and strict mode sees a single diagnostic
    // (Important 3).
    let src = "main: function () nothing {\n    x: ]\n    (y)\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors, "the broken statement records the failure");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    assert!(
        matches!(block.stmts.last(), Some(Stmt::ExprStmt(_))),
        "the `(y)` sibling is an expression statement: {:?}",
        block.stmts
    );
    let errors = e001(&diags);
    assert_eq!(errors.len(), 1, "exactly one E001: {errors:?}");
}

/// Parses `src` on a thread with a compile's stack: at the nesting
/// limit a debug build needs more than a test thread's.
fn parse_deep(src: String) -> (Program, Diags, SourceMap) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || parse(&src))
        .expect("spawns the parse thread")
        .join()
        .expect("parses without overflowing the stack")
}

/// `main` with `body` as its one statement, then an `after` function.
fn in_main(body: &str) -> String {
    format!("main: function () {{\n    {body}\n}}\n\nafter: function () {{}}\n")
}

#[test]
fn nesting_past_the_limit_is_one_e001() {
    let n = 1000;
    let ifs = format!("{}{}", "if 0x1 {\n".repeat(n), "}\n".repeat(n));
    let cases = [
        (
            "parentheses",
            format!("x: @bit32 = {}0x1{}", "(".repeat(n), ")".repeat(n)),
        ),
        (
            "calls",
            format!("x: @bit32 = {}0x1{}", "f(".repeat(n), ")".repeat(n)),
        ),
        ("ifs", ifs),
        (
            "else ifs",
            format!("if 0x1 {{}}{}", " else if 0x1 {}".repeat(n)),
        ),
        ("loops", format!("{}break", "loop ".repeat(n))),
        (
            "operators",
            format!("x: @bit8 = 0x1{}", " and 0x1".repeat(n)),
        ),
        ("casts", format!("x: @bit8 = 0x1{}", " as @bit8".repeat(n))),
        ("negations", format!("x: @bit32 = {}0x1", "-".repeat(n))),
        ("nots", format!("x: @bit8 = {}0x1", "not ".repeat(n))),
        ("members", format!("x: @bit32 = a{}", ".b".repeat(n))),
        (
            "types",
            format!("x: {}@bit8{} = 0x0", "A[".repeat(n), "]".repeat(n)),
        ),
    ];
    for (what, body) in cases {
        let (program, diags, _) = parse_deep(in_main(&body));
        let errors = e001(&diags);
        assert_eq!(errors.len(), 1, "{what}: exactly one E001: {errors:?}");
        assert!(
            errors[0].msg.contains("nested too deeply"),
            "{what}: {:?}",
            errors[0].msg
        );
        assert!(
            program.items.iter().any(|item| item.name == "after"),
            "{what}: the next item still parses"
        );
    }
}

/// The function's block, the statement and its expression are three
/// levels, so 253 parentheses reach the limit exactly.
#[test]
fn nesting_limit_is_exact() {
    let parens = |n: usize| {
        in_main(&format!(
            "x: @bit32 = {}0x1{}",
            "(".repeat(n),
            ")".repeat(n)
        ))
    };
    let (_, diags, _) = parse_deep(parens(MAX_NESTING - 3));
    assert!(e001(&diags).is_empty(), "{:?}", diags.diagnostics());
    let (_, diags, _) = parse_deep(parens(MAX_NESTING - 2));
    assert_eq!(e001(&diags).len(), 1, "{:?}", diags.diagnostics());
}

/// Writes an expression with its grouping as parentheses.
fn grouping(expr: &Expr) -> String {
    match expr {
        Expr::Ident(name, _) | Expr::Number(name, _) => name.clone(),
        Expr::BinOp { lhs, op, rhs, .. } => {
            format!("({} {op:?} {})", grouping(lhs), grouping(rhs))
        }
        Expr::Cast(value, ty, _) => format!("({} as {})", grouping(value), ty.head()),
        Expr::RefOf { value, .. } => format!("(ref {})", grouping(value)),
        Expr::Not { value, .. } => format!("(not {})", grouping(value)),
        Expr::Member { obj, field, .. } => format!("{}.{field}", grouping(obj)),
        Expr::Call { callee, args, .. } => {
            let args: Vec<String> = args.iter().map(grouping).collect();
            format!("{}({})", grouping(callee), args.join(", "))
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn operators_bind_by_precedence() {
    for (src, want) in [
        (
            "a or b and c == d < e + f * g as T",
            "(a Or (b And (c EqEq (d Lt (e Add (f Mul (g as T)))))))",
        ),
        ("a - b - c", "((a Sub b) Sub c)"),
        ("a == b == c", "((a EqEq b) EqEq c)"),
        ("a * b + c * d", "((a Mul b) Add (c Mul d))"),
        ("a as T * b", "((a as T) Mul b)"),
        ("-a as T", "(@negate(a) as T)"),
        ("- ref -a", "@negate((ref @negate(a)))"),
        ("(a or b) and c", "((a Or b) And c)"),
        ("ref @move(a)", "(ref @move(a))"),
        ("not a == b and c", "(((not a) EqEq b) And c)"),
        ("not a.b()", "(not a.b())"),
        ("not x as T", "((not x) as T)"),
        ("a != b == c", "((a NotEq b) EqEq c)"),
        ("a != b and c", "((a NotEq b) And c)"),
        ("not - not a", "(not @negate((not a)))"),
    ] {
        let (program, diags, _) = parse(&in_main(&format!("x: T = {src}")));
        assert!(!diags.has_errors(), "{src}: {:?}", diags.diagnostics());
        let ItemKind::Func(decl) = &program.items[0].kind else {
            panic!("expected function");
        };
        let Some(FuncBody::Block(block)) = &decl.body else {
            panic!("expected block body");
        };
        let Stmt::Let { value, .. } = &block.stmts[0] else {
            panic!("expected let, got {:?}", block.stmts[0]);
        };
        assert_eq!(grouping(value), want, "{src}");
    }
}

#[test]
fn conditional_items_parse_if_chains_and_matches() {
    let (file, diags, _) = parse(
        "if a { x: @bit8 => 0x1 } else if b { y: @bit8 => 0x2 } else { z: @bit8 => 0x3 }\n\
         match s { .A { using Q as P } .B => using R as P } else { w: @bit8 => 0x4 }\n",
    );
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Conditional(chain) = &file.items[0].kind else {
        panic!("expected a conditional, got {:?}", file.items[0].kind);
    };
    assert!(chain.scrutinee.is_none());
    assert_eq!(chain.arms.len(), 2);
    assert_eq!(chain.els.as_ref().map(Vec::len), Some(1));
    let ItemKind::Conditional(by_tag) = &file.items[1].kind else {
        panic!("expected a conditional, got {:?}", file.items[1].kind);
    };
    assert!(by_tag.scrutinee.is_some());
    assert_eq!(by_tag.arms.len(), 2);
    assert!(matches!(
        by_tag.arms[1].items[0].kind,
        ItemKind::Using { .. }
    ));
}

#[test]
fn a_bare_dot_is_an_empty_tag() {
    // Mid-edit: a `.` with no name is one E001, and the function and the
    // rest of its `match` survive.
    let src = "main: function () nothing {\n    x: Color = .\n    match x {\n        .Red => {}\n        .\n        .Blue => {}\n    }\n}\n";
    let (program, diags, had_errors, _) = parse_with_status(src);
    assert!(had_errors);
    let errors: Vec<_> = diags
        .diagnostics()
        .iter()
        .filter(|d| d.code == "E001")
        .collect();
    assert_eq!(errors.len(), 2, "one E001 per bare `.`: {errors:?}");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let [Stmt::Let { value, .. }, Stmt::Match { arms, .. }] = block.stmts.as_slice() else {
        panic!("both statements survive, got {:?}", block.stmts);
    };
    assert!(matches!(value, Expr::Tag(name, _) if name.is_empty()));
    let names: Vec<&str> = arms
        .iter()
        .map(|arm| match &arm.pattern {
            MatchPattern::Tag { name, .. } => name.as_str(),
            MatchPattern::Literal { .. } => "?",
        })
        .collect();
    assert_eq!(names, ["Red", "", "Blue"]);
}

#[test]
fn a_dot_ending_a_line_takes_no_name() {
    let src = "main: function () nothing {\n    x: Color = .\n    y: Color = . Red\n    p.\n    z: Color = .Red\n}\n";
    let (program, diags, _, _) = parse_with_status(src);
    let errors: Vec<_> = diags
        .diagnostics()
        .iter()
        .filter(|d| d.code == "E001")
        .collect();
    assert_eq!(errors.len(), 2, "{errors:?}");
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected function, got {:?}", program.items[0].kind);
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("expected block body, got {:?}", decl.body);
    };
    let [Stmt::Let { value: x, .. }, Stmt::Let { value: y, .. }, Stmt::ExprStmt(member), Stmt::Let { name, value: z, .. }] =
        block.stmts.as_slice()
    else {
        panic!("every statement survives, got {:?}", block.stmts);
    };
    assert!(matches!(x, Expr::Tag(tag, _) if tag.is_empty()));
    assert!(matches!(y, Expr::Tag(tag, _) if tag == "Red"));
    assert!(matches!(member, Expr::Member { field, .. } if field.is_empty()));
    assert_eq!(name, "z");
    assert!(matches!(z, Expr::Tag(tag, _) if tag == "Red"));
}

#[test]
fn signatures_declare_failure_outs() {
    let (program, diags, _) = parse(
        "a: function () value: @bit8 else nothing {\n}\nb: function () else why: @bit8, code: @bit32 {\n}\nc: function () value: @bit8 {\n}\nE: either {\n    V\n    get: function (self) value: @bit8 else nothing {\n    }\n}\n",
    );
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    let failures = |index: usize| match &program.items[index].kind {
        ItemKind::Func(decl) => (decl.returns.len(), decl.failures.as_ref().map(Vec::len)),
        other => panic!("{other:?}"),
    };
    assert_eq!(failures(0), (1, Some(0)));
    assert_eq!(failures(1), (0, Some(2)));
    assert_eq!(failures(2), (1, None));
    // An enum body's functions are read as function types.
    let ItemKind::Enum { members, .. } = &program.items[3].kind else {
        panic!("{:?}", program.items[3].kind);
    };
    let ItemKind::Func(decl) = &members[0].kind else {
        panic!("{:?}", members[0].kind);
    };
    assert_eq!(decl.failures.as_ref().map(Vec::len), Some(0));
}

#[test]
fn failure_handling_statements() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: A, b: B = f() else -> why: E, code: C {\n        return\n    }\n    c: Box[T].create(x) else {\n        fail\n    }\n    f() else {\n        return\n    }\n    if f() -> d: D, e: E {\n    } else -> why: E {\n    }\n    loop if f() -> line: Text {\n    } else break\n    fail\n}\n",
    );
    let Stmt::Guard {
        bindings,
        captures,
        els,
        ..
    } = &stmts[0]
    else {
        panic!("{:?}", stmts[0]);
    };
    assert_eq!((bindings.len(), captures.len()), (2, 2));
    assert!(matches!(els.stmts.as_slice(), [Stmt::Return { .. }]));
    let Stmt::Guard {
        bindings, value, ..
    } = &stmts[1]
    else {
        panic!("{:?}", stmts[1]);
    };
    assert_eq!(bindings.len(), 1);
    assert!(matches!(value, Expr::Construct { function, .. } if function == "create"));
    assert!(
        matches!(&stmts[2], Stmt::Guard { bindings, captures, .. } if bindings.is_empty() && captures.is_empty())
    );
    let Stmt::If {
        captures,
        else_captures,
        els: Some(els),
        ..
    } = &stmts[3]
    else {
        panic!("{:?}", stmts[3]);
    };
    assert_eq!((captures.len(), else_captures.len()), (2, 1));
    assert!(matches!(**els, Stmt::Block(_)));
    let Stmt::Loop { body, .. } = &stmts[4] else {
        panic!("{:?}", stmts[4]);
    };
    assert!(matches!(&**body, Stmt::If { captures, .. } if captures.len() == 1));
    assert!(matches!(stmts[5], Stmt::Fail { .. }));
}

#[test]
fn failure_syntax_errors() {
    for src in [
        // `fail` takes no value.
        "main: function () nothing {\n    fail 0x1\n}\n",
        // `else` in a signature needs outs or `nothing`.
        "main: function () value: @bit8 else {\n}\n",
        // An `else` with captures needs a block.
        "main: function () nothing {\n    if f() {\n    } else -> why: E return\n}\n",
        // A capture is `name: Type`.
        "main: function () nothing {\n    if f() -> @bit8 {\n    }\n}\n",
    ] {
        let (_, diags, _) = parse(src);
        assert!(diags.has_errors(), "{src}");
    }
}

#[test]
fn aliases_parse() {
    let src = "Format: alias @format_args\nBytes: alias List[@bit8]\nCallback: alias function (@bit32) nothing\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let names: Vec<_> = program
        .items
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, ["Format", "Bytes", "Callback"]);
    let ItemKind::Alias { ty, .. } = &program.items[1].kind else {
        panic!("expected an alias, got {:?}", program.items[1].kind);
    };
    let TypeShape::Named { name, args } = &ty.shape else {
        panic!("expected a named type, got {ty:?}");
    };
    assert_eq!(name, "List");
    assert_eq!(args.len(), 1);
    let ItemKind::Alias { ty, .. } = &program.items[2].kind else {
        panic!("expected an alias");
    };
    assert!(matches!(ty.shape, TypeShape::Function(_)));
}

#[test]
fn bad_aliases_are_e001_and_parsing_goes_on() {
    for src in [
        "@condition[T]: alias @bit8\nmain: function () nothing {}\n",
        "Thing: alias ref @bit8\nmain: function () nothing {}\n",
        "@thing: alias @bit8\nmain: function () nothing {}\n",
    ] {
        let (program, diags, _) = parse(src);
        let errors: Vec<_> = diags.diagnostics().iter().map(|d| d.code).collect();
        assert_eq!(errors, ["E001"], "{src}: {diags:?}");
        assert!(
            program.items.iter().any(|item| item.name == "main"),
            "{src}: the next item parses"
        );
    }
}

#[test]
fn aliases_in_type_bodies_parse_for_the_resolver() {
    // Rejected by the resolver (`E036`), like nested types.
    let src = "Thing: structure {\n    Inner: alias @bit8\n}\nKind: either {\n    One\n    Inner: alias @bit8\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected a structure");
    };
    assert!(matches!(members[0].kind, ItemKind::Alias { .. }));
    let ItemKind::Enum { members, .. } = &program.items[1].kind else {
        panic!("expected an either");
    };
    assert!(matches!(members[0].kind, ItemKind::Alias { .. }));
}

#[test]
fn an_fstring_hole_spans_its_braces() {
    let src = "main: function () nothing {\n    x: F = $\"a { n } b {m}\"\n}\n";
    let (program, diags, sm) = parse(src);
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("a function");
    };
    let Some(FuncBody::Block(block)) = &decl.body else {
        panic!("a block body");
    };
    let Stmt::Let {
        value: Expr::FString { parts, .. },
        ..
    } = &block.stmts[0]
    else {
        panic!("an f-string let: {:?}", block.stmts[0]);
    };
    let holes: Vec<(&str, &str)> = parts
        .iter()
        .filter_map(|part| match part {
            FStrPart::Hole { expr, span } => {
                Some((sm.span_text(*span)?, sm.span_text(expr.span())?))
            }
            FStrPart::Lit { .. } => None,
        })
        .collect();
    assert_eq!(holes, vec![("{ n }", "n"), ("{m}", "m")]);
}

/// The doc text of an item (`-` for none).
fn doc_of(item: &Item) -> &str {
    item.doc.as_ref().map_or("-", |doc| doc.text.as_str())
}

#[test]
fn doc_comments_document_declarations() {
    let src = "\
/// A point.
Point: structure {
    /// Across.
    x: @bit8
    /// Its length.
    length: function (self) @bit8 => self.x
    /// Formats it.
    @format: function (self, out: ref @bit8) nothing {
    }
    private {
        /// Hidden.
        y: @bit8
    }
}
/// A shape.
Shape: either {
    /// A dot.
    Dot
    Line: @bit8
}
/// The limit.
limit: @bit8 => 0x10
/// The count.
count: @bit8 = 0x0
/// Bytes.
Bytes: alias @byte_buffer
/// The entry.
main: function () nothing {
    /// Nothing: a local takes no doc.
    x: @bit8 = 0x1
}
";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors());
    let docs: Vec<&str> = program.items.iter().map(doc_of).collect();
    assert_eq!(
        docs,
        vec![
            "A point.",
            "A shape.",
            "The limit.",
            "The count.",
            "Bytes.",
            "The entry."
        ]
    );
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("structure");
    };
    let ItemKind::Private { items } = &members[3].kind else {
        panic!("private block");
    };
    assert_eq!(
        members[..3].iter().map(doc_of).collect::<Vec<_>>(),
        vec!["Across.", "Its length.", "Formats it."]
    );
    assert_eq!(doc_of(&items[0]), "Hidden.");
    let ItemKind::Enum { variants, .. } = &program.items[1].kind else {
        panic!("either");
    };
    let variant_docs: Vec<Option<&str>> = variants
        .iter()
        .map(|variant| variant.doc.as_ref().map(|doc| doc.text.as_str()))
        .collect();
    assert_eq!(variant_docs, vec![Some("A dot."), None]);
}

#[test]
fn stray_doc_comments_are_plain_comments() {
    let src = "\
/// Before a `using`.
using Standard
/// Before a `private` block.
private {
    helper: function () nothing {
    }
}
/// Split by a blank line.

main: function () nothing {
}
/// At the end.
";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors());
    assert!(program.items.iter().all(|item| item.doc.is_none()));
    let ItemKind::Private { items } = &program.items[1].kind else {
        panic!("private block");
    };
    assert!(items[0].doc.is_none());
}

#[test]
fn a_failed_item_keeps_its_own_header() {
    let header = |src: &str| {
        let (program, _, _) = parse(src);
        program.items.last().map(|item| match item.kind {
            ItemKind::Error { function } => (item.name.clone(), function),
            _ => (String::new(), false),
        })
    };
    assert_eq!(
        header("main: function ( {\n}\n"),
        Some(("main".to_owned(), true))
    );
    assert_eq!(
        header("f: extern \"\" function ()\n"),
        Some(("f".to_owned(), true))
    );
    // A member that failed inside it is not the object's header: the object is there, with that member.
    let (program, _, _) = parse("Holder: structure {\n    main: function (\n");
    let holder = program.items.last().expect("an item");
    assert_eq!(holder.name, "Holder");
    let ItemKind::Object { members, .. } = &holder.kind else {
        panic!("a structure: {holder:?}");
    };
    assert_eq!(members[0].name, "main");
    assert!(matches!(
        members[0].kind,
        ItemKind::Error { function: true }
    ));
    // `:` where a name belongs: no header was read.
    assert_eq!(header(": Int\n"), Some((String::new(), false)));
}

#[test]
fn compound_assignment_is_a_statement() {
    for (src, want) in [
        ("x += 0x1", BinOp::Add),
        ("x -= 0x1", BinOp::Sub),
        ("p.x *= 0x1", BinOp::Mul),
        ("x /= 0x1", BinOp::Div),
        ("x %= 0x1", BinOp::Mod),
    ] {
        let (program, diags, _) = parse(&in_main(src));
        assert!(!diags.has_errors(), "{src}: {:?}", diags.diagnostics());
        let ItemKind::Func(decl) = &program.items[0].kind else {
            panic!("expected function");
        };
        let Some(FuncBody::Block(block)) = &decl.body else {
            panic!("expected block body");
        };
        let Stmt::CompoundAssign { op, op_span, .. } = &block.stmts[0] else {
            panic!(
                "{src}: expected compound assignment, got {:?}",
                block.stmts[0]
            );
        };
        assert_eq!(*op, want, "{src}");
        assert_eq!(op_span.hi.0 - op_span.lo.0, 2, "{src}");
    }
    // Not an expression.
    let (_, diags, _) = parse(&in_main("f(x += 0x1)"));
    assert!(diags.has_errors());
}

#[test]
fn test_blocks_parse() {
    let src = "/// Doubles.\ntest \"adds two numbers\" {\n    value: @bit32 = 0x1\n}\n\ntest: function () nothing {\n    test: @bit32 = 0x1\n}\n";
    let (program, diags, sm) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    assert_eq!(program.items.len(), 2);
    let item = &program.items[0];
    let ItemKind::Test {
        name_span, body, ..
    } = &item.kind
    else {
        panic!("expected a test");
    };
    assert_eq!(item.name, "adds two numbers");
    assert_eq!(sm.span_text(*name_span), Some("\"adds two numbers\""));
    assert_eq!(body.stmts.len(), 1);
    assert!(item.doc.is_some());
    // `test` without a string after it is still a name.
    assert!(matches!(program.items[1].kind, ItemKind::Func(_)));
    assert_eq!(program.items[1].name, "test");
}

#[test]
fn bad_test_names_are_e001() {
    for src in [
        "test \"\" {\n}\n",
        "test \"  \" {\n}\n",
        "test \"a\nb\" {\n}\n",
    ] {
        let (_, diags, _) = parse(src);
        assert!(
            diags.diagnostics().iter().any(|d| d.code == "E001"),
            "{src:?}"
        );
    }
}

#[test]
fn a_test_in_a_type_body_is_e001() {
    let (_, diags, _) = parse("Point: structure {\n    x: @bit32\n    test \"x\" {\n    }\n}\n");
    assert!(
        diags.diagnostics().iter().any(|d| d.code == "E001"),
        "{diags:?}"
    );
}

#[test]
fn readonly_parameters_parse() {
    let src = "show: function (point: readonly Point, self: readonly List[T], test: ref function (readonly Int) Bool) nothing {\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Func(func) = &program.items[0].kind else {
        panic!("expected a function");
    };
    let point = &func.params[0].ty;
    assert!(point.is_readonly && point.is_ref, "{point:?}");
    assert_eq!(point.name(), Some("Point"));
    let list = &func.params[1].ty;
    assert!(list.is_readonly && list.is_ref, "{list:?}");
    let test = &func.params[2].ty;
    assert!(test.is_ref && !test.is_readonly, "{test:?}");
    let TypeShape::Function(function) = &test.shape else {
        panic!("expected a function type, got {test:?}");
    };
    assert!(function.params[0].ty.is_readonly, "{function:?}");
}

#[test]
fn readonly_is_a_contextual_word() {
    // A type, field or local may still be named `readonly`: the word
    // starts a readonly type only before a type on the same line.
    let src = "readonly: structure {\n    readonly: @bit32\n}\n\nshow: function (value: readonly, values: ref List[readonly]) nothing {\n    readonly: readonly = readonly { readonly = 0x1 }\n}\n";
    let (_, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
}

#[test]
fn readonly_of_a_reference_or_function_is_e001() {
    for (src, message) in [
        (
            "f: function (x: readonly ref Int) nothing {\n}\n",
            "already a reference",
        ),
        (
            "f: function (x: readonly readonly Int) nothing {\n}\n",
            "written once",
        ),
        (
            "f: function (x: readonly function () nothing) nothing {\n}\n",
            "a function value",
        ),
    ] {
        let (_, diags, _) = parse(src);
        assert!(
            diags
                .diagnostics()
                .iter()
                .any(|d| d.code == "E001" && d.msg.contains(message)),
            "{src}: {diags:?}"
        );
    }
}

#[test]
fn lent_parameters_parse() {
    let src = "fill: function (target: lent Buffer, self: lent List[T], each: ref function (lent Int) nothing) nothing {\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Func(func) = &program.items[0].kind else {
        panic!("expected a function");
    };
    let target = &func.params[0].ty;
    assert!(
        target.is_lent && target.is_ref && !target.is_readonly,
        "{target:?}"
    );
    assert_eq!(target.name(), Some("Buffer"));
    assert!(func.params[1].ty.is_lent, "{:?}", func.params[1].ty);
    let each = &func.params[2].ty;
    assert!(each.is_ref && !each.is_lent, "{each:?}");
    let TypeShape::Function(function) = &each.shape else {
        panic!("expected a function type, got {each:?}");
    };
    assert!(function.params[0].ty.is_lent, "{function:?}");
}

#[test]
fn lent_is_a_contextual_word() {
    let src = "lent: structure {\n    lent: @bit32\n}\n\nshow: function (value: lent, values: ref List[lent]) nothing {\n    lent: lent = lent { lent = 0x1 }\n}\n";
    let (_, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
}

#[test]
fn lent_of_a_reference_or_function_is_e001() {
    for (src, message) in [
        (
            "f: function (x: lent ref Int) nothing {\n}\n",
            "already a reference",
        ),
        (
            "f: function (x: lent readonly Int) nothing {\n}\n",
            "written once",
        ),
        (
            "f: function (x: readonly lent Int) nothing {\n}\n",
            "written once",
        ),
        (
            "f: function (x: lent function () nothing) nothing {\n}\n",
            "a function value",
        ),
    ] {
        let (_, diags, _) = parse(src);
        assert!(
            diags
                .diagnostics()
                .iter()
                .any(|d| d.code == "E001" && d.msg.contains(message)),
            "{src}: {diags:?}"
        );
    }
}

#[test]
fn guards_assign_and_if_values_capture() {
    let stmts = main_stmts(
        "main: function () nothing {\n    x.y = f() else -> why: E {\n        return\n    }\n    z = if f() -> a: A, b: B then a else -> why: E => why\n}\n",
    );
    assert!(matches!(
        &stmts[0],
        Stmt::Guard { bindings, target: Some(Expr::Member { .. }), captures, .. }
            if bindings.is_empty() && captures.len() == 1
    ));
    let Stmt::Assign {
        value:
            Expr::IfValue {
                captures,
                else_captures,
                ..
            },
        ..
    } = &stmts[1]
    else {
        panic!("{:?}", stmts[1]);
    };
    assert_eq!((captures.len(), else_captures.len()), (2, 1));
}

#[test]
fn fixed_locals() {
    let stmts = main_stmts(
        "main: function () nothing {\n    a: A => 1\n    b: A = 1\n    c: A, d: B => f()\n    e: A => f() else {\n        return\n    }\n}\n",
    );
    assert!(matches!(&stmts[0], Stmt::Let { fixed: true, .. }));
    assert!(matches!(&stmts[1], Stmt::Let { fixed: false, .. }));
    assert!(
        matches!(&stmts[2], Stmt::MultiLet { bindings, .. } if bindings.iter().all(|b| b.fixed))
    );
    assert!(matches!(&stmts[3], Stmt::Guard { bindings, .. } if bindings[0].fixed));
}

#[test]
fn assembly_functions() {
    let (program, diags, _) = parse(
        "port_write: assembly function (port: @bit16, value: @bit8) nothing {\n    \"movw %di, %dx\"\n    \"outb %al, %dx\"\n    \"ret\"\n}\nassembly: function () nothing {}\n",
    );
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("expected a function");
    };
    assert!(decl.is_extern && decl.body.is_none());
    let lines: Vec<&str> = decl
        .assembly
        .iter()
        .flatten()
        .map(|line| line.text.as_str())
        .collect();
    assert_eq!(lines, ["movw %di, %dx", "outb %al, %dx", "ret"]);
    // `assembly` is a word only before `function`.
    assert_eq!(program.items[1].name, "assembly");

    for (src, message) in [
        (
            "f: assembly function () nothing {\n}\n",
            "needs at least one line",
        ),
        (
            "f: assembly function () nothing {\n    ret\n}\n",
            "a string (one line of assembly)",
        ),
        (
            "f: assembly function (x: @bit8, ...) nothing {\n    \"ret\"\n}\n",
            "only `extern` functions can take `...`",
        ),
    ] {
        let (_, diags, _) = parse(src);
        let text = format!("{:?}", diags.diagnostics());
        assert!(text.contains(message), "{src}: {text}");
    }
}

#[test]
fn unsafe_references_parse() {
    let src = "Box: structure {\n    data: unsafe ref T\n    unsafe: @bit32\n}\n";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{diags:?}");
    let ItemKind::Object { members, .. } = &program.items[0].kind else {
        panic!("expected a structure");
    };
    let ItemKind::Field { ty } = &members[0].kind else {
        panic!("expected a field");
    };
    assert!(ty.is_unsafe && ty.is_ref && !ty.is_readonly, "{ty:?}");
    assert_eq!(ty.name(), Some("T"));
}

#[test]
fn unsafe_of_unknown_or_a_function_is_e001() {
    for (src, message) in [
        (
            "f: function (x: unsafe ref unknown) nothing {\n}\n",
            "never checked",
        ),
        (
            "f: function (x: unsafe ref function () nothing) nothing {\n}\n",
            "never checked",
        ),
    ] {
        let (_, diags, _) = parse(src);
        assert!(
            diags
                .diagnostics()
                .iter()
                .any(|d| d.code == "E001" && d.msg.contains(message)),
            "{src}: {diags:?}"
        );
    }
}

/// `thread_local` marks a global only before a type on its line: elsewhere
/// it is a name.
#[test]
fn thread_local_is_contextual() {
    let src = "depth: thread_local Int = 0
blank: thread_local @bit32
thread_local: Int = 1
odd: thread_local
last: Int = 2
";
    let (program, diags, _) = parse(src);
    assert!(!diags.has_errors(), "{:?}", diags.diagnostics());
    let marks: Vec<bool> = program
        .items
        .iter()
        .map(|item| match item.kind {
            ItemKind::Global { thread_local, .. } => thread_local,
            _ => panic!("{item:?}"),
        })
        .collect();
    assert_eq!(marks, [true, true, false, false, false]);
}

/// An argument may be a closure without the word `function`, and without the
/// `()` before a block, and is what the long form is.
#[test]
fn an_argument_closure_leaves_out_function() {
    let pairs = [
        ("{ x() }", "function () { x() }"),
        ("{}", "function () {}"),
        ("() => 1", "function () => 1"),
        ("() { x() }", "function () { x() }"),
        ("(a) { x(a) }", "function (a) { x(a) }"),
        ("(a, b: T[@bit8]) => a", "function (a, b: T[@bit8]) => a"),
        ("(a) r: @bit8 { r = a }", "function (a) r: @bit8 { r = a }"),
        ("(a) @bit8 => a", "function (a) @bit8 => a"),
        ("(a) A.B => a", "function (a) A.B => a"),
        ("(a) readonly T => a", "function (a) readonly T => a"),
        (
            "(a) (l: T, h: T) { l = a }",
            "function (a) (l: T, h: T) { l = a }",
        ),
        ("(a) => g((b) => a)", "function (a) => g(function (b) => a)"),
    ];
    let closures = |argument: &str| {
        let (program, diags, _) =
            parse(&format!("f: function () nothing {{ g(1, {argument}) }}\n"));
        assert!(!diags.has_errors(), "{argument}");
        let ItemKind::Func(decl) = &program.items[0].kind else {
            panic!("a function");
        };
        let facts = |closure: &lilac_ast::Closure| {
            let decl = &closure.decl;
            let params: Vec<_> = decl.params.iter().map(|param| param.name.clone()).collect();
            (
                params,
                decl.returns.len(),
                closure.writes_outs,
                closure.names.clone(),
            )
        };
        decl.closures.iter().map(facts).collect::<Vec<_>>()
    };
    for (short, long) in pairs {
        let found = closures(short);
        assert!(!found.is_empty(), "{short}");
        assert_eq!(found, closures(long), "{short}");
    }
}

/// What only starts like a closure is the value it was.
#[test]
fn an_argument_in_parentheses_is_no_closure() {
    for argument in [
        "(a)",
        "(a + b) * c",
        "(a).b",
        "(a)(b)",
        "(a) as T",
        "(a), (b)",
        "(a) == b",
    ] {
        let (program, diags, _) = parse(&format!("f: function () nothing {{ g({argument}) }}\n"));
        assert!(!diags.has_errors(), "{argument}");
        let ItemKind::Func(decl) = &program.items[0].kind else {
            panic!("a function");
        };
        assert!(decl.closures.is_empty(), "{argument}");
    }
}

/// A closure half written, or without `function` where it is no argument, is
/// one error.
#[test]
fn a_misplaced_short_closure_is_one_error() {
    let cases = [
        (
            "g(())",
            "expected `=>` or `{` to start the closure's body, found `)`",
        ),
        (
            "g((a) r: @bit8)",
            "expected `=>` or `{` to start the closure's body, found `)`",
        ),
        ("x = (a) => a", "a closure here starts with `function`"),
        ("x = () { y() }", "a closure here starts with `function`"),
        ("g(1 + (a) => a)", "a closure here starts with `function`"),
    ];
    for (statement, message) in cases {
        let (_, diags, _) = parse(&format!("f: function () nothing {{\n{statement}\n}}\n"));
        let found: Vec<_> = diags
            .diagnostics()
            .iter()
            .map(|found| found.msg.to_string())
            .collect();
        assert_eq!(found, [message], "{statement}");
    }
}

/// A function written as a value: with a body it is a closure, listed in its
/// function with the names in it; without one it is a type.
#[test]
fn closures_are_values_with_a_body() {
    let (program, diags, _) = parse(
        "f: function (work: scoped function (@bit8) nothing) nothing {\n    g(function (a, b: @bit8) => a)\n    g(function () x: @bit8 { x = y })\n    h: function (n: @bit8) @bit8 => g(function (m) => n)\n    @has_method(T, f, function (ref T) @bit8)\n}\n",
    );
    assert!(!diags.has_errors());
    let ItemKind::Func(decl) = &program.items[0].kind else {
        panic!("a function");
    };
    assert_eq!((decl.implicit, decl.generic_params.len()), (1, 1));
    assert_eq!(decl.closures.len(), 4, "{:?}", decl.closures);
    let first = &decl.closures[0];
    assert!(!first.writes_outs);
    assert!(matches!(first.decl.params[0].ty.shape, TypeShape::Omitted));
    assert_eq!(first.names.as_slice(), ["a", "b", "bit8"]);
    assert!(decl.closures[1].writes_outs);
    // The inner one ends first.
    assert_eq!(decl.closures[2].decl.params[0].name, "m");
    assert_eq!(decl.closures[3].decl.params[0].name, "n");
}

/// A generic argument is a type, or a value where it can only be one. A name
/// alone reads as a type: only the parameter says.
#[test]
fn generic_arguments_that_are_values() {
    for (arg, is_value) in [
        ("5", true),
        ("-1", true),
        ("\"a\"", true),
        (".Rows", true),
        ("(A)", true),
        ("not A", true),
        ("A * 2", true),
        ("A.B + 1", true),
        ("size(3)", true),
        ("A { x = 1 }", true),
        ("Box[Int].SIZE", true),
        ("@size_of(T)", true),
        ("A as Int", true),
        ("A", false),
        ("A.B", false),
        ("@bit8", false),
        ("Box[A * 2]", false),
        ("@array(T, 4)", false),
        ("@builtin.Target.Os", false),
        ("ref A", false),
        ("readonly A", false),
        ("ref function (A) B", false),
    ] {
        let (program, diags, _) = parse(&format!("x: Row[T, {arg}] = y"));
        assert_eq!(diags.error_count(), 0, "{arg}");
        let ItemKind::Global { ty, .. } = &program.items[0].kind else {
            panic!("{arg}: {:?}", program.items[0].kind);
        };
        let shape = &ty.args()[1].shape;
        assert_eq!(
            matches!(shape, TypeShape::Value(_)),
            is_value,
            "{arg}: {shape:?}"
        );
    }
}

/// Code in which the parser goes back over tokens that it read.
const GOES_BACK: &str = "@note: function (a: Int) nothing {}

main: function () nothing {
    a: Int = (1) + (b)
    c: List[Int].new(3)
    d: Shapes.Box.make[Int](4)
    e: @array(Int, 4) = @array(Int, 4) {}
    f: function (n: Int) nothing { w(n) }
    each((n) => (n) + 1)
    match a {
        Kind.Small => w(1)
        Kind.Large -> size: Int => w(size)
    }
}
";

/// A `}` that opens nothing is passed over, and what stands around it is read as if it weren't there.
#[test]
fn a_brace_passed_over_changes_nothing_else() {
    let read = |text: &str| {
        let (tokens, errors) = lilac_lex::Lexer::lex_all(text, FileId(0));
        assert!(errors.is_empty(), "{text}");
        let mut diags = lilac_error::Diags::new();
        let mut parser = Parser::new(tokens, FileId(0)).with_nodes();
        let nodes = parser.parse_program(&mut diags).nodes;
        (parser, nodes, diags.diagnostics().len())
    };
    let (whole, nodes, errors) = read(GOES_BACK);
    assert_eq!(errors, 0);

    let mut passed = 0;
    for (behind, token) in whole.tokens.iter().enumerate() {
        let (before, after) = GOES_BACK.split_at(token.span.hi.0 as usize);
        let text = format!("{before} }} {after}");
        let (parser, found, errors) = read(&text);
        let is_passed = parser
            .tokens
            .get(behind + 1)
            .is_some_and(|token| token.kind == TokenKind::StrayBrace);
        if !is_passed {
            continue;
        }
        passed += 1;
        assert_eq!(errors, 1, "{text}");
        // Its place among the tokens without the brace.
        let place = |at: u32| at - u32::from(at as usize > behind + 1);
        let found: Vec<_> = found
            .iter()
            .map(|node| (node.kind, node.part, place(node.first), place(node.end)))
            .collect();
        let wanted: Vec<_> = nodes
            .iter()
            .map(|node| (node.kind, node.part, node.first, node.end))
            .collect();
        assert_eq!(found, wanted, "{text}");
    }
    assert!(passed > 60, "only {passed}");
}

/// Looking ahead gives what going there gives, with braces that are missing and others that are too many.
#[test]
fn looking_ahead_is_going_there() {
    let whole = lilac_lex::Lexer::lex_all(GOES_BACK, FileId(0)).0;
    let mut missing = 0;
    for token in &whole {
        let (lo, hi) = (token.span.lo.0 as usize, token.span.hi.0 as usize);
        let is_brace = matches!(token.kind, TokenKind::LBrace | TokenKind::RBrace);
        let texts = [
            format!("{} }} {}", &GOES_BACK[..hi], &GOES_BACK[hi..]),
            format!("{} {{ {}", &GOES_BACK[..hi], &GOES_BACK[hi..]),
            format!("{}{}", &GOES_BACK[..lo], &GOES_BACK[hi..]),
        ];
        for text in &texts[..if is_brace { 3 } else { 2 }] {
            let mut parser = Parser::new(lilac_lex::Lexer::lex_all(text, FileId(0)).0, FileId(0));
            while parser.peek().kind != TokenKind::Eof {
                missing += usize::from(parser.missing_brace().is_some());
                let ahead: Vec<Token> = (0..4).map(|ahead| parser.peek_at(ahead).clone()).collect();
                let begin = parser.place();
                for token in ahead {
                    assert_eq!(
                        (token.kind, token.span),
                        (parser.peek().kind, parser.peek().span),
                        "{text}"
                    );
                    parser.step();
                }
                (parser.pos, parser.taken) = (begin.0, begin);
                let is_there = parser.missing_brace().is_none();
                let span = parser.peek().span;
                parser.step();
                assert!(!is_there || parser.prev_span() == span, "{text}");
            }
        }
    }
    assert!(missing > 25, "only {missing}");
}
