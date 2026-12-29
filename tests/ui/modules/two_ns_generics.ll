; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.b_use() #0 {
entry:
  %x = alloca [8 x i8], align 8
  store i64 2, ptr %x, align 8
  %0 = call i64 @"b.GenBox[y].get"(ptr %x)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %x = alloca [4 x i8], align 4
  store i32 1, ptr %x, align 4
  %0 = call i32 @"a.GenBox[m].get"(ptr %x)
  call void @.root.b_use()
  ret void
}

; Function Attrs: noredzone
define i64 @"b.GenBox[y].get"(ptr %in0) #0 {
entry:
  %0 = load i64, ptr %in0, align 8
  ret i64 %0
}

; Function Attrs: noredzone
define i32 @"a.GenBox[m].get"(ptr %in0) #0 {
entry:
  %0 = load i32, ptr %in0, align 4
  ret i32 %0
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
