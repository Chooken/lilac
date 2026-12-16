/* LLVM 18's Windows libraries name libxml2s.lib, which its release does not
 * ship. Only LLVMWindowsManifest calls it, and Lilac never does, so empty
 * functions satisfy the linker. CI builds this (.github/workflows/ci.yml);
 * on a machine of your own, see AGENTS.md. */
#define STUB(name) void name(void) {}
STUB(xmlAddChild)
STUB(xmlCopyNamespace)
STUB(xmlDocDumpFormatMemoryEnc)
STUB(xmlDocGetRootElement)
STUB(xmlDocSetRootElement)
STUB(xmlFree)
STUB(xmlFreeDoc)
STUB(xmlFreeNode)
STUB(xmlFreeNs)
STUB(xmlKeepBlanksDefault)
STUB(xmlNewDoc)
STUB(xmlNewNs)
STUB(xmlNewProp)
STUB(xmlReadMemory)
STUB(xmlSetGenericErrorFunc)
STUB(xmlStrdup)
STUB(xmlUnlinkNode)
