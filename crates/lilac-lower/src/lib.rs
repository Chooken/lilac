//! HIR -> LIR lowering: places, ownership, and control flow.
//!
//! Ownership is decided by typeck's ownership pass, and lowering follows it:
//!
//! - A [`lilac_hir::HirExprKind::Move`] reads its place bit for bit. Reading
//!   any other *place* (local, field, dereference) into a new owner copies
//!   it: the type's `@on_copy` hook, or copy glue when only its fields have
//!   hooks, or a plain bit copy. Every other expression is a fresh value
//!   and moves.
//! - Locals drop where a [`HirStmt::Drop`] says; a fresh value nobody takes
//!   is dropped at the end of its statement (or by the early exit leaving
//!   it). A drop flag ([`HirFunc::flags`]) is set when its place is
//!   initialized and cleared when it is moved out.
//! - Dropping runs the type's `@on_drop`, then drops every field (drop glue).
//! - Assignment evaluates the new value, handles the old one as its
//!   [`lilac_hir::HirOld`] says (`@on_override(ref old, ref new)`, then a
//!   drop, for a full place), then moves the new one in.
//!
//! Arguments always reach the callee in a fresh place (the callee owns and may
//! modify its parameters). Every function zeroes its return slots on entry:
//! storage is zero-filled, but an out is empty until it is set.

#![forbid(unsafe_code)]

mod calls;
mod control;
mod elements;
mod equality;
mod expr;
mod globals;
mod intrinsics;
mod notes;
mod numeric;
mod ownership;
mod shares;
mod symbols;
mod tables;
mod tags;
mod vectors;

pub use globals::global_symbol;
use shares::Joined;
pub use symbols::check_extern_signatures;
use symbols::extern_symbol;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use lilac_hir::{FuncKey, HirFunc, HirPath, HirProgram, HirStmt, Layout, LocalId};
use lilac_ir::{
    ConvertOp, Label, LirAbi, LirBlock, LirConst, LirExport, LirFunc, LirInst, LirLayout,
    LirLayoutKind, LirModule, LirOperand, LirOrigin, LirTerm, LirTy, PlaceName, Reg, Symbol,
};
use lilac_resolve::Resolved;
use lilac_span::hash::{HashMap, HashSet};
use lilac_span::parallel;
use lilac_span::{BytePos, SourceMap, Span};
use lilac_target::Target;
use lilac_ty::{TypeId, TypeKind, TypeRef, Types};

/// Lowered LIR plus each function's source name.
pub struct Lowered {
    /// The module.
    pub module: LirModule,
    /// LIR symbol -> name as written in source (`Holder[@bit32].make`);
    /// stack traces print these.
    pub names: HashMap<String, String>,
    /// The calls that `@fields` and `@build` wrote out, with the fields they
    /// are for ([`HirProgram::field_calls`]).
    pub field_calls: lilac_ir::FieldCalls,
    /// LIR symbol of every function instance.
    pub symbols: HashMap<FuncKey, Symbol>,
    /// LIR symbol -> the function's named variables, for debug
    /// information.
    pub variables: HashMap<String, Vec<lilac_ir::debug::LirVariable>>,
    /// Layout name -> the type's name as written, for debug information.
    pub type_names: HashMap<String, String>,
    /// Layout name -> the either's variants, for debug information.
    pub variants: HashMap<String, Vec<lilac_ir::debug::DebugVariant>>,
    /// What `@entry` calls through `@root` ([`HirProgram::roots`]).
    pub roots: Vec<Symbol>,
}

/// What is asked of [`lower`].
#[derive(Clone, Copy, Debug)]
pub struct Asked {
    /// Without it, what tests for a program's mistake (`@check_failed`, an
    /// index of `@array_at`, a divisor) is taken as never failing.
    pub runtime_checks: bool,
    /// Whether each function keeps no more than the checks read
    /// ([`lilac_ir::keep_checked_part`]).
    pub only_checked: bool,
}

/// Lowers checked, error-free HIR to LIR for `target` (which fixes every
/// layout and `@size_of`); `sources` locates `@panic` sites. When `cancel` is
/// set (a newer compile is due), lowering stops before the next function and
/// the module is incomplete.
#[must_use]
pub fn lower(
    hir: &HirProgram,
    res: &Resolved,
    types: &Types,
    sources: &SourceMap,
    target: Target,
    asked: Asked,
    cancel: Option<&AtomicBool>,
) -> Lowered {
    let mut lower = Lower::new(hir, res, types, sources, target);
    lower.checks = asked.runtime_checks;
    lower.only_checked = asked.only_checked;
    lower.lower_globals();
    let shares = parallel::batches(
        hir.funcs.len(),
        || (),
        |(), batch| lower.lower_share(&hir.funcs[batch], cancel),
    );
    let mut joined = Joined::default();
    for share in shares {
        lower.join(share, &mut joined);
    }
    lower.add_noting();
    let roots = hir
        .roots
        .iter()
        .filter_map(|&def| {
            let key = FuncKey {
                def,
                args: Vec::new(),
            };
            lower.symbols.get(&key).cloned()
        })
        .collect();
    let symbol = |key: &FuncKey| {
        lower
            .symbols
            .get(key)
            .map(|symbol| symbol.as_str().to_owned())
    };
    let field_calls = hir
        .field_calls
        .iter()
        .filter_map(|((caller, callee), fields)| {
            Some(((symbol(caller)?, symbol(callee)?), fields.join(" and ")))
        })
        .collect();
    let type_names = lower
        .type_names
        .iter()
        .map(|(&id, name)| (name.clone(), lower.types.display(id)))
        .collect();
    let variants = debug_variants(hir, &lower.type_names);
    let mut module = lower.module;
    module.layouts = Arc::unwrap_or_clone(lower.layouts);
    Lowered {
        module,
        names: lower.names,
        field_calls,
        symbols: Arc::unwrap_or_clone(lower.symbols),
        variables: lower.variables,
        type_names,
        variants,
        roots,
    }
}

/// Each either's variants, by its layout's name in `type_names`.
fn debug_variants(
    hir: &HirProgram,
    type_names: &HashMap<TypeId, String>,
) -> HashMap<String, Vec<lilac_ir::debug::DebugVariant>> {
    let eithers = hir.layouts.iter().filter_map(|(id, layout)| match layout {
        Layout::Enum {
            variants, numbers, ..
        } => Some((type_names.get(id)?.clone(), variants, numbers)),
        _ => None,
    });
    eithers
        .map(|(either, variants, numbers)| {
            let variants = variants.iter().zip(numbers);
            let variants = variants.map(|((name, payload), &number)| {
                let name = name.clone();
                lilac_ir::debug::DebugVariant {
                    name,
                    number,
                    has_payload: payload.is_some(),
                }
            });
            (either, variants.collect())
        })
        .collect()
}

impl<'a> Lower<'a> {
    /// A lowering that knows no function or layout yet.
    fn empty(
        hir: &'a HirProgram,
        res: &'a Resolved,
        types: &'a Types,
        sources: &'a SourceMap,
        target: Target,
    ) -> Self {
        Self {
            hir,
            res,
            types,
            sources,
            names: HashMap::default(),
            target,
            checks: true,
            only_checked: false,
            notes: false,
            module: LirModule::new(target),
            layouts: Arc::default(),
            data_names: HashMap::default(),
            format_names: HashMap::default(),
            symbols: Arc::default(),
            externs: Arc::default(),
            drop_glue: HashMap::default(),
            copy_glue: HashMap::default(),
            equality_glue: HashMap::default(),
            needs_equality: HashMap::default(),
            needs_drop: HashMap::default(),
            needs_copy: HashMap::default(),
            type_names: Arc::default(),
            funcs: Arc::default(),
            variables: HashMap::default(),
            tables: 0,
        }
    }

    /// A lowering of `hir` with every function's symbol and every layout
    /// registered.
    fn new(
        hir: &'a HirProgram,
        res: &'a Resolved,
        types: &'a Types,
        sources: &'a SourceMap,
        target: Target,
    ) -> Self {
        let mut lower = Self::empty(hir, res, types, sources, target);
        let funcs = hir.funcs.iter().map(|func| (func.key.clone(), func));
        lower.funcs = Arc::new(funcs.collect());
        for func in &hir.funcs {
            let symbol = lower.symbol_of(func);
            if func.body.is_none() {
                Arc::make_mut(&mut lower.externs).insert(func.key.clone());
            } else {
                let name = lower.display_of(func);
                lower.names.insert(symbol.clone(), name);
            }
            Arc::make_mut(&mut lower.symbols).insert(func.key.clone(), symbol.into());
        }
        let mut ids: Vec<TypeId> = hir.layouts.keys().copied().collect();
        ids.sort_by_key(|id| id.0);
        let type_names = ids.iter().map(|id| (*id, types.mangle(*id)));
        lower.type_names = Arc::new(type_names.collect());
        for id in ids {
            lower.lay_out(id);
        }
        lower
    }

    /// Adds the layout of type `id` to the module, computed by
    /// `lilac-layout` for the target, after the layouts of every type it
    /// holds by value (directly or as array elements), whose sizes it
    /// needs. Typeck rejected by-value cycles (`E053`) and types larger
    /// than the target allows (`E067`), so this always succeeds.
    fn lay_out(&mut self, id: TypeId) {
        let name = self.type_name(id);
        if self.layouts.contains_key(&name) {
            return;
        }
        let Some(layout) = self.hir.layouts.get(&id) else {
            return;
        };
        let slots = layout.slots();
        for (_, ty) in &slots {
            if !ty.is_ref {
                self.lay_out_held(ty.id);
            }
        }
        let fields = slots
            .iter()
            .map(|(name, ty)| (name.clone(), self.lir_ty(*ty)))
            .collect();
        let kind = match layout {
            Layout::Object { .. } => LirLayoutKind::Struct,
            Layout::Enum { .. } => LirLayoutKind::Tagged,
            Layout::Union { .. } => LirLayoutKind::Union,
        };
        match LirLayout::new(kind, fields, &self.layouts, &self.target) {
            Ok(layout) => {
                Arc::make_mut(&mut self.layouts).insert(name, layout);
            }
            Err(error) => lilac_error::bug!(
                Span::dummy(),
                "type `{name}` has no layout on `{}`: {error}",
                self.target
            ),
        }
    }

    /// Lays out the named type `id` is or (as an array) holds.
    fn lay_out_held(&mut self, id: TypeId) {
        match self.types.kind(id) {
            TypeKind::Array { elem, .. } => self.lay_out_held(*elem),
            TypeKind::Object(_) | TypeKind::Instance { .. } => self.lay_out(id),
            _ => {}
        }
    }
}

struct Lower<'a> {
    hir: &'a HirProgram,
    res: &'a Resolved,
    types: &'a Types,
    /// Locates `@panic` sites.
    sources: &'a SourceMap,
    /// Source name of every function with a body, by LIR symbol.
    names: HashMap<String, String>,
    /// The target: every layout, and `@bit_native`'s width.
    target: Target,
    /// Whether the program checks for its own mistakes as it runs.
    checks: bool,
    /// Whether functions keep only what the checks after lowering read.
    only_checked: bool,
    /// Whether something lowered here calls `@note`.
    notes: bool,
    /// What was lowered so far; its layouts are in `layouts`.
    module: LirModule,
    /// Each layout, by name. This and the other [`Arc`]s are whole before the
    /// first function is lowered, and every thread reads them.
    layouts: Arc<HashMap<String, LirLayout>>,
    /// The data constant holding some bytes.
    data_names: HashMap<Vec<u8>, Symbol>,
    /// The template of some pieces and formatters.
    format_names: HashMap<(Vec<Vec<u8>>, Vec<Symbol>), Symbol>,
    /// LIR symbol of every function instance.
    symbols: Arc<HashMap<FuncKey, Symbol>>,
    /// `extern` instances (C ABI calls).
    externs: Arc<HashSet<FuncKey>>,
    /// Drop routine per type (a hook or generated glue).
    drop_glue: HashMap<TypeId, Symbol>,
    /// Copy routine per type (a hook or generated glue).
    copy_glue: HashMap<TypeId, Symbol>,
    /// The routine comparing each type part by part.
    equality_glue: HashMap<TypeId, Symbol>,
    needs_equality: HashMap<TypeId, bool>,
    needs_drop: HashMap<TypeId, bool>,
    needs_copy: HashMap<TypeId, bool>,
    /// The LIR name of each laid-out object and enum type, encoded once
    /// ([`Lower::type_name`]).
    type_names: Arc<HashMap<TypeId, String>>,
    /// Every function instance by key.
    funcs: Arc<HashMap<FuncKey, &'a HirFunc>>,
    /// Each lowered function's named variables ([`Lowered::variables`]).
    variables: HashMap<String, Vec<lilac_ir::debug::LirVariable>>,
    /// How many tables `match` values made ([`Lower::table_value`]).
    tables: usize,
}

/// A place: a named LIR place, or a `ref` place holding the address of one.
#[derive(Clone, Debug)]
enum Place {
    Direct(PlaceName),
    Indirect(PlaceName),
}

impl Place {
    fn name(&self) -> &PlaceName {
        match self {
            Self::Direct(name) | Self::Indirect(name) => name,
        }
    }
}

/// Temporaries of one block (or expression region).
#[derive(Default)]
struct Scope {
    /// Fresh values nobody took yet (dropped at the end of their statement).
    temps: Vec<Temp>,
}

/// A fresh value that its scope drops.
#[derive(Clone)]
struct Temp {
    place: PlaceName,
    ty: TypeRef,
    /// How many scopes of arms it still outlives ([`lilac_hir::HirExpr::lasts`]).
    lasts: u16,
    /// Whether it is there, for one that an arm made which may not have run. The
    /// flag is zero from the function's start and again after the drop, since a
    /// loop comes back.
    flag: Option<PlaceName>,
}

impl Temp {
    fn new(place: PlaceName, ty: TypeRef) -> Self {
        Self {
            place,
            ty,
            lasts: 0,
            flag: None,
        }
    }
}

/// Per-function emission state.
struct FnState {
    ins: Vec<(PlaceName, LirTy)>,
    outs: Vec<(PlaceName, LirTy)>,
    blocks: Vec<LirBlock>,
    label: Label,
    insts: Vec<LirInst>,
    open: bool,
    labels: u32,
    regs: u32,
    tmps: u32,
    /// LIR place of every declared local.
    places: HashMap<LocalId, PlaceName>,
    /// Place names in use (shadowing gets `.N` suffixes).
    used: HashSet<PlaceName>,
    /// Hoisted entry-block allocations.
    allocas: Vec<LirInst>,
    /// Place types.
    place_tys: HashMap<PlaceName, LirTy>,
    scopes: Vec<Scope>,
    /// `(head label, exit label, scope depth)` per enclosing loop.
    loops: Vec<(Label, Label, usize)>,
}

impl FnState {
    fn tmp_lir(&mut self, lir: LirTy, span: Span) -> PlaceName {
        self.tmps += 1;
        let place = PlaceName::new(format!("tmp.{}", self.tmps));
        self.used.insert(place.clone());
        self.alloca(&place, lir, span);
        place
    }

    /// The value at `place`, read now: a direct place as itself; through a
    /// reference, a scalar is loaded into a register and an aggregate is
    /// copied into a fresh place (registers hold only scalars).
    fn read_place(&mut self, place: &Place, lir: &LirTy, span: Span) -> LirOperand {
        match place {
            Place::Direct(name) => LirOperand::Place(name.clone()),
            Place::Indirect(name) if lir.is_scalar() => {
                let reg = self.reg();
                self.emit(LirInst::Load {
                    src: name.clone(),
                    dst: reg.clone(),
                    ty: lir.clone(),
                    span,
                });
                LirOperand::Reg(reg)
            }
            Place::Indirect(name) => {
                let copy = self.tmp_lir(lir.clone(), span);
                self.emit(LirInst::CopyDeref {
                    src: name.clone(),
                    dst: copy.clone(),
                    span,
                });
                LirOperand::Place(copy)
            }
        }
    }

    /// Copies the value at `place` into `dst` ([`Self::read_place`] with
    /// no temporary in between for an aggregate behind a reference).
    fn read_into(&mut self, place: &Place, lir: &LirTy, dst: &PlaceName, span: Span) {
        match place {
            Place::Indirect(name) if !lir.is_scalar() => self.emit(LirInst::CopyDeref {
                src: name.clone(),
                dst: dst.clone(),
                span,
            }),
            _ => {
                let value = self.read_place(place, lir, span);
                self.emit(LirInst::CopyPlace {
                    src: value,
                    dst: dst.clone(),
                    span,
                });
            }
        }
    }

    fn write(&mut self, place: &Place, value: LirOperand, span: Span) {
        match place {
            Place::Direct(name) => self.emit(LirInst::CopyPlace {
                src: value,
                dst: name.clone(),
                span,
            }),
            Place::Indirect(name) => self.emit(LirInst::Store {
                src: value,
                dst: name.clone(),
                span,
            }),
        }
    }

    /// A scalar operand in a register (an aggregate never is one).
    fn reg_of(&mut self, operand: LirOperand, lir: &LirTy, span: Span) -> Reg {
        if !lir.is_scalar() {
            lilac_error::bug!(span, "the aggregate `{lir}` read into a register");
        }
        match operand {
            LirOperand::Reg(reg) => reg,
            LirOperand::Place(place) => {
                let reg = self.reg();
                self.emit(LirInst::CopyReg {
                    src: LirOperand::Place(place),
                    dst: reg.clone(),
                    ty: lir.clone(),
                    span,
                });
                reg
            }
        }
    }

    fn new() -> Self {
        Self {
            ins: Vec::new(),
            outs: Vec::new(),
            blocks: Vec::new(),
            label: "entry".into(),
            insts: Vec::new(),
            open: true,
            labels: 0,
            regs: 0,
            tmps: 0,
            places: HashMap::default(),
            used: HashSet::default(),
            allocas: Vec::new(),
            place_tys: HashMap::default(),
            scopes: vec![Scope::default()],
            loops: Vec::new(),
        }
    }

    fn emit(&mut self, inst: LirInst) {
        if !self.open {
            self.labels += 1;
            self.label = Label::new(format!("l.{}", self.labels));
            self.open = true;
        }
        self.insts.push(inst);
    }

    /// A register holding the constant `value`.
    fn constant(&mut self, value: LirConst, ty: LirTy, span: Span) -> LirOperand {
        let reg = self.reg();
        self.emit(LirInst::Const {
            dst: reg.clone(),
            value,
            ty,
            span,
        });
        LirOperand::Reg(reg)
    }

    /// `convert bitcast` of `src` to `ty` into a fresh register.
    fn bitcast(&mut self, src: Reg, ty: LirTy, span: Span) -> Reg {
        let dst = self.reg();
        self.emit(LirInst::Convert {
            op: ConvertOp::Bitcast,
            src,
            dst: dst.clone(),
            ty,
            span,
        });
        dst
    }

    fn end(&mut self, term: LirTerm) {
        if !self.open {
            return;
        }
        self.blocks.push(LirBlock {
            label: std::mem::take(&mut self.label),
            insts: std::mem::take(&mut self.insts),
            span: term.span(),
            term,
        });
        self.open = false;
    }

    fn at(&mut self, label: Label) {
        self.label = label;
        self.open = true;
    }

    fn label(&mut self) -> Label {
        self.labels += 1;
        Label::new(format!("l.{}", self.labels))
    }

    fn reg(&mut self) -> Reg {
        self.regs += 1;
        Reg::new(self.regs.to_string())
    }

    fn branch(&mut self, target: &Label, span: Span) {
        self.end(LirTerm::Branch {
            target: target.clone(),
            span,
        });
    }

    /// A fresh name for a place, avoiding collisions.
    fn place_name(&mut self, base: &str) -> PlaceName {
        let mut name = PlaceName::new(base);
        let mut counter = 0;
        while !self.used.insert(name.clone()) {
            counter += 1;
            name = PlaceName::new(format!("{base}.{counter}"));
        }
        name
    }

    fn alloca(&mut self, place: &PlaceName, ty: LirTy, span: Span) {
        self.place_tys.insert(place.clone(), ty.clone());
        self.allocas.push(LirInst::Alloca {
            ty,
            place: place.clone(),
            span,
        });
    }

    /// Closes the function; an open block falls off the end at `span`.
    fn finish(mut self, name: Symbol, inline: bool, origin: LirOrigin, span: Span) -> LirFunc {
        self.end(LirTerm::Return { span });
        if let Some(first) = self.blocks.first_mut() {
            let mut insts = std::mem::take(&mut self.allocas);
            insts.append(&mut first.insts);
            first.insts = insts;
        }
        LirFunc {
            name,
            ins: self.ins,
            outs: self.outs,
            is_extern: false,
            abi: LirAbi::Places,
            origin,
            export: None,
            variadic: false,
            inline,
            blocks: self.blocks,
        }
    }
}

/// The last byte of `span`: a block's closing `}`, where its scope ends.
fn end_of(span: Span) -> Span {
    if span.is_dummy() || span.is_empty() {
        return span;
    }
    Span {
        lo: BytePos(span.hi.0 - 1),
        ..span
    }
}

/// Where a statement's temporaries die: the statement's own expression.
fn stmt_span(stmt: &HirStmt) -> Span {
    match stmt {
        HirStmt::MultiLet { call, .. } => call.span,
        HirStmt::Assign { place, value, .. } if place.span.file == value.span.file => Span {
            lo: place.span.lo.min(value.span.lo),
            hi: place.span.hi.max(value.span.hi),
            file: place.span.file,
        },
        HirStmt::Let { value, .. } | HirStmt::Assign { value, .. } => value.span,
        HirStmt::Expr(expr) | HirStmt::Note(expr) => expr.span,
        HirStmt::Return(span)
        | HirStmt::Fail(span)
        | HirStmt::Break(span)
        | HirStmt::Continue(span)
        | HirStmt::Drop { span, .. } => *span,
        HirStmt::If { cond, .. } => cond.span,
        HirStmt::Loop(block) | HirStmt::Block(block) => block.span,
        HirStmt::Match { scrutinee, .. } => scrutinee.span,
    }
}

fn is_fresh(place: &PlaceName) -> bool {
    place.as_str().starts_with("tmp.")
}

impl Lower<'_> {
    // ---- names and types ---------------------------------------------------

    fn lir_ty(&self, ty: TypeRef) -> LirTy {
        let base = match self.types.kind(ty.id) {
            // A function is a value only behind `ref` (`E077`).
            TypeKind::Func { .. } if ty.is_ref => return LirTy::opaque_ref(),
            TypeKind::Func { .. } => {
                lilac_error::bug!(Span::dummy(), "a function type lowered by value")
            }
            TypeKind::Bit8 => LirTy::Bit(8),
            TypeKind::Bit16 => LirTy::Bit(16),
            TypeKind::Bit32 => LirTy::Bit(32),
            TypeKind::Bit64 => LirTy::Bit(64),
            TypeKind::BitNative => LirTy::BitNative,
            TypeKind::FBit16 => LirTy::FBit(16),
            TypeKind::FBit32 => LirTy::FBit(32),
            TypeKind::FBit64 => LirTy::FBit(64),
            TypeKind::FBit128 => LirTy::FBit(128),
            TypeKind::ByteBuffer => LirTy::byte_buffer(),
            TypeKind::FormatArgs { .. } => LirTy::format_args(),
            TypeKind::Unknown => LirTy::Named("unknown".to_owned()),
            TypeKind::Object(_) | TypeKind::Instance { .. } => LirTy::Named(self.type_name(ty.id)),
            TypeKind::Array { elem, len } => {
                LirTy::Array(Box::new(self.lir_ty(TypeRef::value(*elem))), len.settled())
            }
            TypeKind::Vector { elem, len } => {
                LirTy::Vector(Box::new(self.lir_ty(TypeRef::value(*elem))), *len)
            }
            TypeKind::Param { .. } | TypeKind::Value { .. } | TypeKind::Error => {
                LirTy::Named("error".to_owned())
            }
        };
        if ty.is_ref {
            base.to_ref()
        } else {
            base
        }
    }

    /// The size and alignment of a LIR type, read from the module's layouts
    /// (never computed here). Every type lowering sizes was checked to fit.
    fn lir_size_align(&self, ty: &LirTy) -> lilac_layout::SizeAlign {
        lilac_ir::size_align(&self.layouts, ty, &self.target).unwrap_or_else(|| {
            lilac_error::bug!(Span::dummy(), "`{ty}` has no size on `{}`", self.target)
        })
    }

    /// Width of an integer type, or `None` for anything else.
    fn int_width(&self, ty: TypeRef) -> Option<u32> {
        match self.lir_ty(ty) {
            LirTy::Bit(bits) => Some(u32::from(bits)),
            LirTy::BitNative => Some(self.native_bits()),
            _ => None,
        }
    }

    /// `@bit_native`'s width in bits.
    fn native_bits(&self) -> u32 {
        self.target.bit_native_width()
    }

    fn layout(&self, ty: TypeId) -> Option<&Layout> {
        self.hir.layouts.get(&ty)
    }

    /// LIR field index and name of a payload variant: after the tag and
    /// the payloads before it, or a `tagless either`'s own index.
    fn payload_field(&self, ty: TypeId, variant: u32) -> (u32, String) {
        let variants = match self.layout(ty) {
            Some(Layout::Enum { variants, .. }) => variants,
            Some(Layout::Union { variants }) => {
                return (variant, variants[variant as usize].0.clone());
            }
            _ => lilac_error::bug!(Span::dummy(), "payload of a non-either type"),
        };
        let before = variants[..variant as usize]
            .iter()
            .filter(|(_, payload)| payload.is_some())
            .count();
        (
            u32::try_from(before + 1).unwrap_or(u32::MAX),
            variants[variant as usize].0.clone(),
        )
    }

    fn field_name(&self, ty: TypeId, index: u32) -> (String, TypeRef) {
        match self.layout(ty) {
            Some(Layout::Object { fields } | Layout::Union { variants: fields }) => {
                fields[index as usize].clone()
            }
            _ => lilac_error::bug!(Span::dummy(), "field of a non-structure type"),
        }
    }

    /// Field or payload types of an aggregate, or an array's element.
    fn slot_types(&self, ty: TypeId) -> Vec<TypeRef> {
        if let Some((elem, _)) = self.elements_of(TypeRef::value(ty)) {
            return vec![elem];
        }
        match self.layout(ty) {
            Some(Layout::Object { fields } | Layout::Union { variants: fields }) => {
                fields.iter().map(|(_, ty)| *ty).collect()
            }
            Some(Layout::Enum { variants, .. }) => {
                variants.iter().filter_map(|(_, ty)| *ty).collect()
            }
            None => Vec::new(),
        }
    }

    // ---- functions -------------------------------------------------------------

    fn lower_func(&mut self, func: &HirFunc) -> LirFunc {
        let symbol = self.symbol(&func.key);
        let mut state = FnState::new();
        let extern_ = func.body.is_none();
        let mut anonymous = 0;
        for (list, prefix) in [(&func.params, "arg"), (&func.returns, "out")] {
            for id in list {
                let local = func.local(*id);
                let base = if local.name.is_empty() {
                    anonymous += 1;
                    format!("{prefix}.{anonymous}")
                } else {
                    local.name.clone()
                };
                let place = state.place_name(&base);
                let ty = if extern_ {
                    self.abi_ty(local.ty).0
                } else {
                    self.lir_ty(local.ty)
                };
                state.place_tys.insert(place.clone(), ty.clone());
                state.places.insert(*id, place.clone());
                if prefix == "arg" {
                    state.ins.push((place, ty));
                } else {
                    state.outs.push((place, ty));
                }
            }
        }
        let Some(body) = &func.body else {
            return LirFunc {
                name: symbol,
                ins: state.ins,
                outs: state.outs,
                is_extern: true,
                abi: LirAbi::C,
                origin: LirOrigin::Program,
                export: None,
                variadic: self
                    .res
                    .def(func.key.def)
                    .func()
                    .is_some_and(|decl| decl.variadic),
                inline: false,
                blocks: Vec::new(),
            };
        };
        for (place, _) in state.outs.clone() {
            state.emit(LirInst::Zero {
                place,
                span: func.span,
            });
        }
        for flag in func.flags.iter().map(|(_, flag)| flag).chain(&func.slots) {
            let place = self.declare(&mut state, func, *flag);
            state.emit(LirInst::Zero {
                place,
                span: func.span,
            });
        }
        for id in &func.params {
            Self::mark(&mut state, func, &HirPath::local(*id), true, func.span);
        }
        for stmt in &body.stmts {
            if !state.open {
                break;
            }
            self.lower_stmt(&mut state, func, stmt);
        }
        let end = end_of(body.span);
        if state.open {
            self.drop_scope(&mut state, 0, end);
        }
        let def = self.res.def(func.key.def);
        let hook = matches!(def.kind, lilac_resolve::DefKind::Hook(_))
            && def.parent.is_none()
            && lilac_hir::platform_hook_symbol(&def.name).is_some();
        let origin = if hook {
            LirOrigin::Hook
        } else {
            LirOrigin::Program
        };
        let variables = if self.only_checked {
            Vec::new()
        } else {
            Self::variables_of(func, &state)
        };
        if !variables.is_empty() {
            self.variables.insert(symbol.as_str().to_owned(), variables);
        }
        let mut lowered = state.finish(symbol, func.inline, origin, end);
        lowered.export = self.export_of(func);
        lowered
    }

    /// The variables of `func` a debugger shows: its named parameters,
    /// outs and locals, by the places lowering gave them.
    fn variables_of(func: &HirFunc, state: &FnState) -> Vec<lilac_ir::debug::LirVariable> {
        let mut seen: HashSet<LocalId> = HashSet::default();
        let ordered = func
            .params
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, u32::try_from(index + 1).ok()))
            .chain(func.returns.iter().map(|id| (*id, None)))
            .chain(
                (0..func.locals.len())
                    .map(|index| (LocalId(u32::try_from(index).unwrap_or(u32::MAX)), None)),
            );
        let blocks = blocks_of(func);
        let mut variables = Vec::new();
        for (id, argument) in ordered {
            if !seen.insert(id) {
                continue;
            }
            let local = func.local(id);
            let Some(place) = state.places.get(&id) else {
                continue;
            };
            if local.name.is_empty() {
                continue;
            }
            variables.push(lilac_ir::debug::LirVariable {
                place: place.clone(),
                name: local.name.clone(),
                argument,
                span: local.span,
                block: blocks.get(&id).copied(),
            });
        }
        variables
    }

    /// The C entry of an `export`: its symbol and each slot's C type.
    fn export_of(&self, func: &HirFunc) -> Option<LirExport> {
        let decl = self.res.def(func.key.def).func()?;
        if !decl.is_export {
            return None;
        }
        let abi = |ids: &[LocalId]| -> Vec<LirTy> {
            ids.iter()
                .map(|id| self.abi_ty(func.local(*id).ty).0)
                .collect()
        };
        Some(LirExport {
            symbol: Symbol::new(extern_symbol(self.res, func.key.def)),
            ins: abi(&func.params),
            outs: abi(&func.returns),
        })
    }

    /// Declares a local's place (zeroed alloca) and returns it.
    fn declare(&mut self, state: &mut FnState, func: &HirFunc, id: LocalId) -> PlaceName {
        let local = func.local(id);
        let base = if local.name.is_empty() {
            format!("l.{}", id.0)
        } else {
            local.name.clone()
        };
        let place = state.place_name(&base);
        let ty = self.lir_ty(local.ty);
        state.alloca(&place, ty, local.span);
        state.places.insert(id, place.clone());
        place
    }
}

/// The block each local of `func` lives in, but for those of its whole body.
fn blocks_of(func: &HirFunc) -> HashMap<LocalId, Span> {
    let mut found = HashMap::default();
    let Some(body) = &func.body else {
        return found;
    };
    let mut blocks = vec![body];
    while let Some(block) = blocks.pop() {
        for stmt in &block.stmts {
            match stmt {
                HirStmt::Let { local, .. } => {
                    found.insert(*local, block.span);
                }
                HirStmt::MultiLet { locals, .. } => {
                    found.extend(locals.iter().map(|local| (*local, block.span)));
                }
                HirStmt::If { then, els, .. } => blocks.extend([then, els]),
                HirStmt::Loop(inner) | HirStmt::Block(inner) => blocks.push(inner),
                HirStmt::Match { arms, els, .. } => {
                    for arm in arms {
                        found.extend(arm.capture.map(|local| (local, arm.body.span)));
                        blocks.push(&arm.body);
                    }
                    blocks.push(els);
                }
                _ => {}
            }
        }
    }
    body.walk_exprs(&mut |expr| match &expr.kind {
        lilac_hir::HirExprKind::Bind { locals, body, .. } => {
            found.extend(locals.iter().map(|local| (*local, body.span)));
        }
        lilac_hir::HirExprKind::Match { arms, .. } => {
            for arm in arms {
                found.extend(arm.capture.map(|local| (local, arm.value.span)));
            }
        }
        _ => {}
    });
    found.retain(|_, span| *span != body.span && !span.is_dummy());
    found
}

#[cfg(test)]
mod tests;
