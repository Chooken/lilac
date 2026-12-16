; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

define void @.lilac.main() {
entry:
  %holder = alloca [20 x i8], align 4
  store i64 0, ptr %holder, align 4
  %address.i10 = getelementptr inbounds i8, ptr %holder, i64 8
  store i64 0, ptr %address.i10, align 4
  %address.i9 = getelementptr inbounds i8, ptr %holder, i64 16
  store i32 0, ptr %address.i9, align 4
  %tmp.1 = alloca [20 x i8], align 4
  store i64 0, ptr %tmp.1, align 4
  %address.i8 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %address.i8, align 4
  %address.i7 = getelementptr inbounds i8, ptr %tmp.1, i64 16
  store i32 0, ptr %address.i7, align 4
  %tmp.2 = alloca [16 x i8], align 4
  store i64 0, ptr %tmp.2, align 4
  %address.i6 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %address.i6, align 4
  %slot = alloca ptr, align 8
  store ptr null, ptr %slot, align 8
  %tmp.3 = alloca ptr, align 8
  store ptr null, ptr %tmp.3, align 8
  %count = alloca i64, align 8
  store i64 0, ptr %count, align 8
  store i64 0, ptr %tmp.1, align 4
  %address.i5 = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %address.i5, align 4
  %address.i4 = getelementptr inbounds i8, ptr %tmp.1, i64 16
  store i32 0, ptr %address.i4, align 4
  store i8 1, ptr %tmp.1, align 1
  store i64 0, ptr %tmp.2, align 4
  %address.i3 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %address.i3, align 4
  %address.i2 = getelementptr inbounds i8, ptr %tmp.1, i64 4
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %address.i2, ptr align 4 %tmp.2, i64 16, i1 false)
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %holder, ptr align 4 %tmp.1, i64 20, i1 false)
  %address.i1 = getelementptr inbounds i8, ptr %holder, i64 4
  store ptr %address.i1, ptr %tmp.3, align 8
  %0 = load ptr, ptr %tmp.3, align 8
  %address.i = getelementptr inbounds i8, ptr %0, i64 8
  store ptr %address.i, ptr %slot, align 8
  %1 = load ptr, ptr %slot, align 8
  store i32 7, ptr %1, align 4
  store i64 4, ptr %count, align 8
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #0

attributes #0 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
