; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [2 x i8] c"x\00"
@0 = private unnamed_addr constant [1 x i8] c"a"
@1 = private unnamed_addr constant [1 x i8] c"b"
@fmt0 = private unnamed_addr constant <{ i64, i64, ptr, ptr, i64, ptr, ptr }> <{ i64 1, i64 1, ptr @0, ptr @"@format(ReR3OutE)", i64 1, ptr @1, ptr null }>, align 8

define void @"@format(ReR3OutE)"(ptr %in0, ptr %in1) {
entry:
  ret void
}

define void @.lilac.main() {
entry:
  %0 = alloca [8 x i8], align 8
  %part = alloca [16 x i8], align 8
  store i64 0, ptr %part, align 8
  %address.i5 = getelementptr inbounds i8, ptr %part, i64 8
  store i64 0, ptr %address.i5, align 8
  %tmp.1 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.1, align 8
  %address.i4 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %address.i4, align 8
  %msg = alloca [16 x i8], align 8
  store i64 0, ptr %msg, align 8
  %address.i3 = getelementptr inbounds i8, ptr %msg, i64 8
  store i64 0, ptr %address.i3, align 8
  %tmp.2 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.2, align 8
  %address.i2 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %address.i2, align 8
  %address.i1 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store ptr @c0, ptr %address.i1, align 8
  store i64 1, ptr %tmp.1, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %part, ptr align 8 %tmp.1, i64 16, i1 false)
  store ptr %part, ptr %0, align 8
  store ptr @fmt0, ptr %tmp.2, align 8
  %address.i = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store ptr %0, ptr %address.i, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %msg, ptr align 8 %tmp.2, i64 16, i1 false)
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #0

attributes #0 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
