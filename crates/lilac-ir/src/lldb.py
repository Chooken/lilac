"""Written by `lilac build`: how lldb shows the program's eithers. Load it with

    command script import <this file>

and it loads the files of the libraries (`link.lldb`) too.
"""
import lldb

# Each either's variants by tag number: the name, and whether it has a payload.
VARIANTS = {}

# The files of the libraries and of the project.
FILES = []


def tag_and_payload(value):
    """The variant a value is (`None` for a number of no variant), and what it
    holds."""
    value = value.GetNonSyntheticValue()
    kind = value.GetType()
    name = (kind.GetPointeeType() if kind.IsPointerType() else kind).GetName()
    tag = value.GetChildMemberWithName('tag').GetValueAsUnsigned(0)
    variant, has_payload = VARIANTS[name].get(tag, (None, False))
    if not has_payload:
        return variant, None
    return variant, value.GetChildMemberWithName('payload').GetChildMemberWithName(variant)


def either(value, _):
    variant, payload = tag_and_payload(value)
    if variant is None:
        return 'no variant has this tag'
    if payload is None:
        return variant
    return f'{variant}({payload.GetSummary() or payload.GetValue() or "{...}"})'


class EitherChildren:
    """What the variant holds, where one line does not say it all."""

    def __init__(self, value, _):
        self.value = value
        self.payload = None

    def update(self):
        _, payload = tag_and_payload(self.value)
        says_all = payload is not None and (payload.GetSummary() or payload.GetValue())
        self.payload = None if says_all and not payload.IsSynthetic() else payload
        return False

    def num_children(self):
        return 0 if self.payload is None else 1

    def has_children(self):
        return self.payload is not None

    def get_child_at_index(self, index):
        return self.payload if index == 0 else None

    def get_child_index(self, name):
        return 0 if self.payload is not None and self.payload.GetName() == name else -1


def text(value, _):
    """A `@byte_buffer`."""
    value = value.GetNonSyntheticValue()
    count = value.GetChildMemberWithName('len').GetValueAsUnsigned(0)
    address = value.GetChildMemberWithName('data').GetValueAsUnsigned(0)
    if count == 0:
        return '""'
    error = lldb.SBError()
    data = value.GetProcess().ReadMemory(address, min(count, 1 << 16), error)
    return f'"{data.decode("utf-8", "replace")}"' if error.Success() else '(not readable)'


def __lldb_init_module(debugger, _):
    for file in FILES:
        debugger.HandleCommand(f'command script import "{file}"')
    category = debugger.CreateCategory('lilac')
    category = category if category.IsValid() else debugger.GetCategory('lilac')
    hidden = lldb.eTypeOptionHideChildren | lldb.eTypeOptionHideValue
    for name in ('@byte_buffer', 'byte_buffer', 'lilac::byte_buffer'):
        summary = lldb.SBTypeSummary.CreateWithFunctionName(f'{__name__}.text', hidden)
        category.AddTypeSummary(lldb.SBTypeNameSpecifier(name), summary)
    for name in VARIANTS:
        known = lldb.SBTypeNameSpecifier(name)
        summary = lldb.SBTypeSummary.CreateWithFunctionName(
            f'{__name__}.either', lldb.eTypeOptionHideValue)
        category.AddTypeSummary(known, summary)
        children = lldb.SBTypeSynthetic.CreateWithClassName(f'{__name__}.EitherChildren')
        category.AddTypeSynthetic(known, children)
    category.SetEnabled(True)
