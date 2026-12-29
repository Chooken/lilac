; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.b_use() #0 {
entry:
  %0 = call i32 @"b.tag[y]"(i64 0)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call i32 @"a.tag[m]"(i32 0)
  call void @.root.b_use()
  ret void
}

; Function Attrs: noredzone
define i32 @"b.tag[y]"(i64 %in0) #0 {
entry:
  ret i32 2
}

; Function Attrs: noredzone
define i32 @"a.tag[m]"(i32 %in0) #0 {
entry:
  ret i32 1
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
