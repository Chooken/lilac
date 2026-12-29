; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [2 x i8] c"x\00"
@0 = private unnamed_addr constant [1 x i8] c"a"
@1 = private unnamed_addr constant [1 x i8] c"b"
@fmt0 = private unnamed_addr constant <{ i64, i64, ptr, ptr, i64, ptr, ptr }> <{ i64 1, i64 1, ptr @0, ptr @"@format(ReR3OutE)", i64 1, ptr @1, ptr null }>, align 8

; Function Attrs: noredzone
define void @"@format(ReR3OutE)"(ptr %in0, ptr %in1) #0 {
entry:
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = alloca [8 x i8], align 8
  %part = alloca [16 x i8], align 8
  store i64 1, ptr %part, align 8
  %tmp.1.sroa.3.0.part.sroa_idx = getelementptr inbounds i8, ptr %part, i64 8
  store i64 ptrtoint (ptr @c0 to i64), ptr %tmp.1.sroa.3.0.part.sroa_idx, align 8
  store ptr %part, ptr %0, align 8
  %1 = ptrtoint ptr %0 to i64
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
