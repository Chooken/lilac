//! Structures and unions: their fields, the records nested in them, and
//! the check that each lays out as C lays it out. A record whose fields
//! cannot be written (a bitfield, a field with no binding, a layout C's
//! rule does not give) is written as its bytes.

use clang::{Entity, EntityKind, Type, TypeKind};
use lilac_target::Scalar;

use super::types::peel;
use super::{local_name, usr, Doc, Extractor, Layout, Pending, Piece};

/// A field as the layout check sees it.
struct Field {
    /// The C name, `None` for an anonymous member.
    c_name: Option<String>,
    size: usize,
    align: usize,
    /// An anonymous member's fields, by C name, with their offsets in it.
    inner: Vec<(String, usize)>,
}

/// What a record's walk found.
#[derive(Default)]
struct Body {
    /// The fields' lines, with their docs.
    pieces: Vec<Piece>,
    fields: Vec<Field>,
    /// Why the record cannot be written field by field.
    opaque: Option<String>,
    /// Lines for the record's doc.
    notes: Vec<String>,
}

/// How C names the record `entity`: `struct Tag`, `union Tag`, or the
/// typedef naming an untagged one.
fn c_type(entity: Entity) -> Option<String> {
    if entity.is_anonymous() {
        return None;
    }
    let name = entity.get_name()?;
    let usr = usr(entity);
    if usr.contains("@SA@") || usr.contains("@UA@") {
        return Some(name);
    }
    let keyword = if entity.get_kind() == EntityKind::UnionDecl {
        "union"
    } else {
        "struct"
    };
    Some(format!("{keyword} {name}"))
}

/// Whether the record `entity` is a C++ class: it has a base, a method, a
/// constructor or another member C has none of.
fn is_class(entity: Entity) -> bool {
    entity.get_children().iter().any(|child| {
        matches!(
            child.get_kind(),
            EntityKind::BaseSpecifier
                | EntityKind::Method
                | EntityKind::Constructor
                | EntityKind::Destructor
                | EntityKind::ConversionFunction
                | EntityKind::FunctionTemplate
                | EntityKind::UsingDeclaration
                | EntityKind::TypeAliasDecl
                | EntityKind::VarDecl
        )
    })
}

/// The element type of `ty` through any arrays.
fn element(ty: Type) -> Type {
    let mut ty = peel(ty);
    while ty.get_kind() == TypeKind::ConstantArray {
        match ty.get_element_type() {
            Some(inner) => ty = peel(inner),
            None => break,
        }
    }
    ty
}

/// Each field's offset, and the size and alignment, by C's rule (which is
/// Lilac's): in order, each at its alignment, or all at 0 in a union.
fn place(fields: &[Field], is_union: bool) -> (Vec<usize>, usize, usize) {
    let mut offsets = Vec::with_capacity(fields.len());
    let mut end: usize = 0;
    let mut align = 1;
    for field in fields {
        let at = if is_union {
            0
        } else {
            end.next_multiple_of(field.align)
        };
        offsets.push(at);
        align = align.max(field.align);
        end = end.max(at + field.size);
    }
    (offsets, end.next_multiple_of(align), align)
}

/// Every C-named field with its offset: an anonymous member's fields at
/// the member's offset plus theirs.
fn flatten(fields: &[Field], offsets: &[usize]) -> Vec<(String, usize)> {
    let mut flat = Vec::new();
    for (field, &at) in fields.iter().zip(offsets) {
        match &field.c_name {
            Some(name) => flat.push((name.clone(), at)),
            None => flat.extend(
                field
                    .inner
                    .iter()
                    .map(|(name, offset)| (name.clone(), at + offset)),
            ),
        }
    }
    flat
}

impl Extractor<'_> {
    /// Names `entity` when it is a record or enum that binds, and the
    /// records and enums declared inside it.
    pub(super) fn name_tags(&mut self, entity: Entity) {
        if Self::is_tag(entity) && !entity.is_anonymous() {
            if let Some(name) = entity.get_name() {
                let key = usr(entity);
                if self.config.binds(&name) && !self.tags.contains_key(&key) {
                    let lilac = self.lilac_name(&name);
                    self.c_names.insert(lilac.clone(), name);
                    self.tags.insert(key, lilac);
                }
            }
        }
        if matches!(
            entity.get_kind(),
            EntityKind::StructDecl | EntityKind::UnionDecl
        ) {
            for child in entity.get_children() {
                if Self::is_tag(child) {
                    self.name_tags(child);
                }
            }
        }
    }

    /// The C name of the bound type `lilac`, when it differs.
    pub(super) fn differing_c_name(&self, lilac: &str) -> Option<String> {
        self.c_names
            .get(lilac)
            .filter(|c_name| *c_name != lilac)
            .cloned()
    }

    /// The C name a link to `lilac` goes by.
    pub(super) fn link_name(&self, lilac: &str) -> String {
        self.c_names
            .get(lilac)
            .cloned()
            .unwrap_or_else(|| lilac.to_owned())
    }

    /// A top-level structure or union: written where it is defined, or,
    /// never defined in the headers, as an empty structure where it is
    /// first declared.
    pub(super) fn record(&mut self, header: &str, entity: Entity) {
        let key = usr(entity);
        let Some(name) = self.tags.get(&key).cloned() else {
            return;
        };
        if self.done.contains(&key) {
            return;
        }
        if entity.is_definition() {
            self.define(header, entity, &name, c_type(entity));
            return;
        }
        if let Some(definition) = entity.get_definition() {
            if self.position(definition).is_some() {
                return;
            }
        }
        self.done.insert(key);
        let doc = Doc::new(entity.get_comment(), self.differing_c_name(&name));
        let text = format!("{name}: structure {{}}");
        let link = self.link_name(&name);
        self.push(header, &link, Pending::plain(name, doc, text));
    }

    /// Writes the record `entity` as `name`, after the records nested in
    /// it; `c_type` is how C names it, when it can. Returns its layout,
    /// `None` when it has none to test.
    fn define(
        &mut self,
        header: &str,
        entity: Entity,
        name: &str,
        c_type: Option<String>,
    ) -> Option<Layout> {
        self.done.insert(usr(entity));
        let ty = entity.get_type()?;
        let is_union = entity.get_kind() == EntityKind::UnionDecl;
        let mut doc = Doc::new(entity.get_comment(), self.differing_c_name(name));
        let link = self.link_name(name);
        if is_class(entity) {
            doc.notes.push(
                "Opaque: a C++ class, so the bindings declare none of it and only its address can be used."
                    .to_owned(),
            );
            self.skip(header, &link, "a C++ class; bound as an empty structure");
            let text = format!("{name}: structure {{}}");
            self.push(header, &link, Pending::plain(name.to_owned(), doc, text));
            return None;
        }
        let (Ok(size), Ok(align)) = (ty.get_sizeof(), ty.get_alignof()) else {
            self.skip(header, &link, "a record libclang gives no layout");
            self.tags.remove(&usr(entity));
            return None;
        };
        let body = self.body(header, entity, name, c_type.as_deref());
        doc.notes = body.notes;
        let (offsets, lilac_size, lilac_align) = place(&body.fields, is_union);
        let fields = flatten(&body.fields, &offsets);
        let misplaced = fields
            .iter()
            .any(|(field, at)| ty.get_offsetof(field).is_ok_and(|bits| bits != at * 8));
        let opaque = body.opaque.or_else(|| {
            (misplaced || lilac_size != size || lilac_align != align)
                .then(|| "C lays it out by another rule (packed, or aligned by hand)".to_owned())
        });
        let layout = Layout {
            lilac: name.to_owned(),
            c_type,
            size,
            align,
            fields: Vec::new(),
        };
        if let Some(reason) = opaque {
            return self.opaque(header, name, doc, layout, &reason);
        }
        let kind = if is_union {
            "tagless either"
        } else {
            "structure"
        };
        let mut pieces = Vec::new();
        if body.pieces.is_empty() {
            pieces.push(Piece::Text(format!("{name}: {kind} {{}}")));
        } else {
            pieces.push(Piece::Text(format!("{name}: {kind} {{\n")));
            pieces.extend(body.pieces);
            pieces.push(Piece::Text("}".to_owned()));
        }
        self.push(
            header,
            &link,
            Pending {
                key: name.to_owned(),
                doc,
                body: pieces,
            },
        );
        let layout = Layout { fields, ..layout };
        self.layouts.push(layout.clone());
        Some(layout)
    }

    /// Writes a record whose fields cannot be written as its bytes, in
    /// integers of its alignment; with no such integer, as an empty
    /// structure only its address is usable through.
    fn opaque(
        &mut self,
        header: &str,
        name: &str,
        mut doc: Doc,
        layout: Layout,
        reason: &str,
    ) -> Option<Layout> {
        let link = self.link_name(name);
        let align = layout.align as u64;
        let integer = [Scalar::Bit8, Scalar::Bit16, Scalar::Bit32, Scalar::Bit64]
            .into_iter()
            .find(|&scalar| self.target.scalar_layout(scalar) == (align, align));
        if !doc.notes.is_empty() {
            doc.notes.push(String::new());
        }
        let (text, layout) = match integer {
            Some(_) if layout.size == 0 => (format!("{name}: structure {{}}"), Some(layout)),
            Some(scalar) => {
                doc.notes.push(format!(
                    "Opaque: {reason}, so the bindings hold its {} bytes and none of its fields.",
                    layout.size
                ));
                self.skip(header, &link, format!("{reason}; bound as opaque bytes"));
                let bits = scalar.size(&self.target) * 8;
                let count = layout.size / layout.align;
                (
                    format!(
                        "{name}: structure {{\n    bytes: @array(Standard.Uint{bits}, {count})\n}}"
                    ),
                    Some(layout),
                )
            }
            None => {
                doc.notes.push(format!(
                    "Opaque: {reason}, and no integer has its alignment of {align}, so only its address can be used."
                ));
                self.skip(
                    header,
                    &link,
                    format!("{reason}; bound as an empty structure"),
                );
                self.tags.retain(|_, bound| bound != name);
                (format!("{name}: structure {{}}"), None)
            }
        };
        self.push(header, &link, Pending::plain(name.to_owned(), doc, text));
        if let Some(layout) = &layout {
            self.layouts.push(layout.clone());
        }
        layout
    }

    /// Walks a record's children: its fields, and the records nested in
    /// it, which are written first.
    fn body(&mut self, header: &str, entity: Entity, name: &str, parent_c: Option<&str>) -> Body {
        let mut body = Body::default();
        let mut anonymous = 0;
        let children = entity.get_children();
        let last_field = children
            .iter()
            .rposition(|child| child.get_kind() == EntityKind::FieldDecl);
        for (index, child) in children.into_iter().enumerate() {
            match child.get_kind() {
                EntityKind::StructDecl | EntityKind::UnionDecl
                    if child.is_anonymous_record_decl() =>
                {
                    anonymous += 1;
                    self.anonymous_member(header, child, name, anonymous, &mut body);
                }
                EntityKind::StructDecl | EntityKind::UnionDecl
                    if !child.is_anonymous() && child.is_definition() =>
                {
                    let key = usr(child);
                    if let Some(nested) = self.tags.get(&key).cloned() {
                        if !self.done.contains(&key) {
                            self.define(header, child, &nested, c_type(child));
                        }
                    }
                }
                EntityKind::EnumDecl if !child.is_anonymous() => self.enumeration(header, child),
                EntityKind::FieldDecl => {
                    self.field(
                        header,
                        child,
                        name,
                        parent_c,
                        Some(index) == last_field,
                        &mut body,
                    );
                }
                _ => {}
            }
        }
        body
    }

    /// A C11 anonymous structure or union member: a type of its own
    /// (`Parent_anonymous`), held by a field `anonymous`.
    fn anonymous_member(
        &mut self,
        header: &str,
        child: Entity,
        parent: &str,
        count: usize,
        body: &mut Body,
    ) {
        let suffix = if count == 1 {
            String::new()
        } else {
            count.to_string()
        };
        let type_name = format!("{parent}_anonymous{suffix}");
        self.tags.insert(usr(child), type_name.clone());
        let Some(layout) = self.define(header, child, &type_name, None) else {
            body.opaque
                .get_or_insert_with(|| "an anonymous member has no layout".to_owned());
            return;
        };
        let what = if child.get_kind() == EntityKind::UnionDecl {
            "union"
        } else {
            "structure"
        };
        let mut doc = Doc::new(child.get_comment(), None);
        doc.notes.push(format!(
            "The anonymous {what} of the C type, whose fields C names as the type's own."
        ));
        body.pieces.push(Piece::Member(doc));
        body.pieces
            .push(Piece::Text(format!("    anonymous{suffix}: {type_name}\n")));
        body.fields.push(Field {
            c_name: None,
            size: layout.size,
            align: layout.align,
            inner: layout.fields,
        });
    }

    /// A field: its line, or why the record is opaque.
    fn field(
        &mut self,
        header: &str,
        field: Entity,
        parent: &str,
        parent_c: Option<&str>,
        last: bool,
        body: &mut Body,
    ) {
        let c_name = field.get_name().unwrap_or_default();
        let Some(ty) = field.get_type() else { return };
        if field.is_bit_field() {
            body.opaque
                .get_or_insert_with(|| format!("its field `{c_name}` is a bitfield"));
            return;
        }
        if last && peel(ty).get_kind() == TypeKind::IncompleteArray {
            body.notes.push(format!(
                "C ends it in the flexible array `{c_name}`, which is not bound: its elements follow it in memory."
            ));
            return;
        }
        let inner = element(ty);
        if inner.get_kind() == TypeKind::Record {
            if let Some(decl) = inner.get_declaration() {
                if decl.is_anonymous() && !self.tags.contains_key(&usr(decl)) {
                    let type_name = format!("{parent}_{c_name}");
                    self.tags.insert(usr(decl), type_name.clone());
                    let nested_c = (peel(ty).get_kind() == TypeKind::Record)
                        .then(|| {
                            parent_c.map(|parent| format!("__typeof__((({parent} *)0)->{c_name})"))
                        })
                        .flatten();
                    self.define(
                        header,
                        decl.get_definition().unwrap_or(decl),
                        &type_name,
                        nested_c,
                    );
                }
            }
        }
        let (Ok(size), Ok(align)) = (ty.get_sizeof(), ty.get_alignof()) else {
            body.opaque
                .get_or_insert_with(|| format!("its field `{c_name}` has no layout"));
            return;
        };
        match self.map(ty) {
            Ok(mapped) => {
                let lilac = local_name(&c_name);
                let renamed = Self::c_name(&c_name, &lilac);
                body.pieces
                    .push(Piece::Member(Doc::new(field.get_comment(), renamed)));
                body.pieces
                    .push(Piece::Text(format!("    {lilac}: {}\n", mapped.stored())));
                body.fields.push(Field {
                    c_name: Some(c_name),
                    size,
                    align,
                    inner: Vec::new(),
                });
            }
            Err(reason) => {
                body.opaque
                    .get_or_insert_with(|| format!("its field `{c_name}` is {reason}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{place, Field};

    fn field(size: usize, align: usize) -> Field {
        Field {
            c_name: Some(String::new()),
            size,
            align,
            inner: Vec::new(),
        }
    }

    #[test]
    fn fields_are_placed_by_c_rule() {
        let fields = [field(1, 1), field(4, 4), field(2, 2)];
        assert_eq!(place(&fields, false), (vec![0, 4, 8], 12, 4));
        assert_eq!(place(&fields, true), (vec![0, 0, 0], 4, 4));
        assert_eq!(place(&[], false), (vec![], 0, 1));
    }
}
