; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

define void @.root.on_windows() {
entry:
  ret void
}

define void @.root.on_linux() {
entry:
  ret void
}

define void @.root.on_macos() {
entry:
  ret void
}

define void @.root.on_bare() {
entry:
  ret void
}

define void @.root.with_libc() {
entry:
  ret void
}

define void @.root.main() {
entry:
  %os = alloca [1 x i8], align 1
  store i8 0, ptr %os, align 1
  %tmp.1 = alloca [1 x i8], align 1
  store i8 0, ptr %tmp.1, align 1
  call void @.root.on_bare()
  call void @.root.with_libc()
  store i8 0, ptr %tmp.1, align 1
  store i8 4, ptr %tmp.1, align 1
  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %os, ptr align 1 %tmp.1, i64 1, i1 false)
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #0

attributes #0 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
