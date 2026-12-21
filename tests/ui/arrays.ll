; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %holder = alloca [20 x i8], align 4
  store i64 0, ptr %holder, align 4
  %0 = getelementptr inbounds i8, ptr %holder, i64 8
  store i64 0, ptr %0, align 4
  %1 = getelementptr inbounds i8, ptr %holder, i64 16
  store i32 0, ptr %1, align 4
  %tmp.1 = alloca [20 x i8], align 4
  store i64 0, ptr %tmp.1, align 4
  %2 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %2, align 4
  %3 = getelementptr inbounds i8, ptr %tmp.1, i64 16
  store i32 0, ptr %3, align 4
  %tmp.2 = alloca [16 x i8], align 4
  store i64 0, ptr %tmp.2, align 4
  %4 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %4, align 4
  %slot = alloca ptr, align 8
  store ptr null, ptr %slot, align 8
  %tmp.3 = alloca ptr, align 8
  store ptr null, ptr %tmp.3, align 8
  %count = alloca i64, align 8
  store i64 0, ptr %count, align 8
  store i64 0, ptr %tmp.1, align 4
  %5 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %5, align 4
  %6 = getelementptr inbounds i8, ptr %tmp.1, i64 16
  store i32 0, ptr %6, align 4
  store i8 1, ptr %tmp.1, align 1
  store i64 0, ptr %tmp.2, align 4
  %7 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %7, align 4
  %8 = getelementptr inbounds i8, ptr %tmp.1, i64 4
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %8, ptr align 4 %tmp.2, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %holder, ptr align 4 %tmp.1, i64 20, i1 false)
  %9 = getelementptr inbounds i8, ptr %holder, i64 4
  store ptr %9, ptr %tmp.3, align 8
  %10 = load ptr, ptr %tmp.3, align 8
  %11 = getelementptr inbounds i8, ptr %10, i64 8
  store ptr %11, ptr %slot, align 8
  %12 = load ptr, ptr %slot, align 8
  store i32 7, ptr %12, align 4
  store i64 4, ptr %count, align 8
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
