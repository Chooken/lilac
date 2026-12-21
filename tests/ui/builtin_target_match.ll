; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.on_windows() #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.on_linux() #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.on_macos() #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.on_bare() #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.with_libc() #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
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
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
