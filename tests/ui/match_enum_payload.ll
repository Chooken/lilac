; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

define void @.lilac.main() {
entry:
  %number = alloca [8 x i8], align 4
  store i64 0, ptr %number, align 4
  %tmp.1 = alloca [8 x i8], align 4
  store i64 0, ptr %tmp.1, align 4
  %some = alloca i32, align 4
  store i32 0, ptr %some, align 4
  %tmp.2 = alloca ptr, align 8
  store ptr null, ptr %tmp.2, align 8
  store i64 0, ptr %tmp.1, align 4
  store i8 0, ptr %tmp.1, align 1
  %address.i1 = getelementptr inbounds i8, ptr %tmp.1, i64 4
  store i32 1, ptr %address.i1, align 4
  call void @llvm.memcpy.p0.p0.i64(ptr align 4 %number, ptr align 4 %tmp.1, i64 8, i1 false)
  br label %l.3

l.3:                                              ; preds = %entry
  %0 = load i8, ptr %number, align 1
  %1 = icmp eq i8 %0, 0
  %2 = zext i1 %1 to i8
  %3 = icmp ne i8 %2, 0
  br i1 %3, label %l.4, label %l.5

l.4:                                              ; preds = %l.3
  %address.i = getelementptr inbounds i8, ptr %number, i64 4
  store ptr %address.i, ptr %tmp.2, align 8
  %4 = load ptr, ptr %tmp.2, align 8
  %5 = load i32, ptr %4, align 4
  store i32 %5, ptr %some, align 4
  br label %l.1

l.5:                                              ; preds = %l.3
  %6 = load i8, ptr %number, align 1
  %7 = icmp eq i8 %6, 1
  %8 = zext i1 %7 to i8
  %9 = icmp ne i8 %8, 0
  br i1 %9, label %l.6, label %l.2

l.6:                                              ; preds = %l.5
  ret void

l.2:                                              ; preds = %l.5
  br label %l.1

l.1:                                              ; preds = %l.2, %l.4
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #0

attributes #0 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
