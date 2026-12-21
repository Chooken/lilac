; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %number = alloca [1 x i8], align 1
  store i8 0, ptr %number, align 1
  %tmp.1 = alloca [1 x i8], align 1
  store i8 0, ptr %tmp.1, align 1
  %tmp.2 = alloca [1 x i8], align 1
  store i8 0, ptr %tmp.2, align 1
  %tmp.3 = alloca [1 x i8], align 1
  store i8 0, ptr %tmp.3, align 1
  store i8 0, ptr %tmp.1, align 1
  store i8 0, ptr %tmp.1, align 1
  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %number, ptr align 1 %tmp.1, i64 1, i1 false)
  store i8 0, ptr %tmp.2, align 1
  store i8 1, ptr %tmp.2, align 1
  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %number, ptr align 1 %tmp.2, i64 1, i1 false)
  store i8 0, ptr %tmp.3, align 1
  store i8 2, ptr %tmp.3, align 1
  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %number, ptr align 1 %tmp.3, i64 1, i1 false)
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
