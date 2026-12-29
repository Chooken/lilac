; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %holder.sroa.0 = alloca [12 x i8], align 4
  %tmp.1 = alloca [20 x i8], align 4
  store i64 0, ptr %tmp.1, align 4
  %tmp.1.8.sroa_idx = getelementptr inbounds i8, ptr %tmp.1, i64 8
  store i64 0, ptr %tmp.1.8.sroa_idx, align 4
  %tmp.1.16.sroa_idx = getelementptr inbounds i8, ptr %tmp.1, i64 16
  store i32 0, ptr %tmp.1.16.sroa_idx, align 4
  store i8 1, ptr %tmp.1, align 4
  %tmp.1.4.sroa_idx = getelementptr inbounds i8, ptr %tmp.1, i64 4
  store i64 0, ptr %tmp.1.4.sroa_idx, align 4
  %tmp.1.12.sroa_idx = getelementptr inbounds i8, ptr %tmp.1, i64 12
  store i64 0, ptr %tmp.1.12.sroa_idx, align 4
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %holder.sroa.0, ptr align 4 %tmp.1, i64 12, i1 false)
  %tmp.1.12.sroa_idx7 = getelementptr inbounds i8, ptr %tmp.1, i64 12
  %tmp.1.12.tmp.1.12.holder.sroa.1.0.copyload = load i32, ptr %tmp.1.12.sroa_idx7, align 4
  %tmp.1.16.sroa_idx8 = getelementptr inbounds i8, ptr %tmp.1, i64 16
  %tmp.1.16.tmp.1.16.holder.sroa.2.0.copyload = load i32, ptr %tmp.1.16.sroa_idx8, align 4
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
