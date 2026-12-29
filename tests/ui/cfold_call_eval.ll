; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@c0 = private unnamed_addr constant [3 x i8] c"AB\00"

; Function Attrs: noredzone
define void @.root.parse(ptr %in0, ptr %out0) #0 {
entry:
  %tmp.1 = alloca [16 x i8], align 8
  %tmp.2 = alloca i64, align 8
  store i64 0, ptr %tmp.2, align 8
  %tmp.3 = alloca [16 x i8], align 8
  %tmp.4 = alloca ptr, align 8
  store ptr null, ptr %tmp.4, align 8
  %tmp.5 = alloca ptr, align 8
  %tmp.6 = alloca i64, align 8
  %tmp.7 = alloca i8, align 1
  store i8 0, ptr %tmp.7, align 1
  store i64 0, ptr %out0, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.1, ptr align 8 %in0, i64 16, i1 false)
  call void @.lilac.byte_buffer_len(ptr %tmp.1, ptr %tmp.2)
  %0 = load i64, ptr %tmp.2, align 8
  call void @llvm.memcpy.p0.p0.i64(ptr align 8 %tmp.3, ptr align 8 %in0, i64 16, i1 false)
  call void @.lilac.byte_buffer_ptr(ptr %tmp.3, ptr %tmp.4)
  %1 = load ptr, ptr %tmp.4, align 8
  br label %l.1

l.1:                                              ; preds = %l.5, %entry
  %acc.0 = phi i64 [ 0, %entry ], [ %7, %l.5 ]
  %i.0 = phi i64 [ 0, %entry ], [ %8, %l.5 ]
  %2 = icmp slt i64 %i.0, %0
  %3 = zext i1 %2 to i8
  %4 = icmp ne i8 %3, 0
  br i1 %4, label %l.3, label %l.4

l.3:                                              ; preds = %l.1
  store ptr %1, ptr %tmp.5, align 8
  store i64 %i.0, ptr %tmp.6, align 8
  call void @.lilac.load_u8(ptr %tmp.5, ptr %tmp.6, ptr %tmp.7)
  %5 = load i8, ptr %tmp.7, align 1
  %6 = zext i8 %5 to i64
  %7 = add i64 %acc.0, %6
  %8 = add i64 %i.0, 1
  br label %l.5

l.4:                                              ; preds = %l.1
  br label %l.2

l.5:                                              ; preds = %l.3
  br label %l.1

l.2:                                              ; preds = %l.4
  store i64 %acc.0, ptr %out0, align 8
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %tmp.1 = alloca i64, align 8
  store i64 0, ptr %tmp.1, align 8
  %tmp.2 = alloca [16 x i8], align 8
  store i64 0, ptr %tmp.2, align 8
  %0 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store i64 0, ptr %0, align 8
  %1 = getelementptr inbounds i8, ptr %tmp.2, i64 8
  store ptr @c0, ptr %1, align 8
  store i64 2, ptr %tmp.2, align 8
  call void @.root.parse(ptr %tmp.2, ptr %tmp.1)
  %2 = load i64, ptr %tmp.1, align 8
  ret void
}

; Function Attrs: noredzone
define void @.lilac.byte_buffer_ptr(ptr %in0, ptr %out0) #0 {
entry:
  %0 = getelementptr inbounds i8, ptr %in0, i64 8
  %1 = load ptr, ptr %0, align 8
  store ptr %1, ptr %out0, align 8
  ret void
}

; Function Attrs: noredzone
define void @.lilac.byte_buffer_len(ptr %in0, ptr %out0) #0 {
entry:
  %0 = load i64, ptr %in0, align 8
  store i64 %0, ptr %out0, align 8
  ret void
}

; Function Attrs: noredzone
define void @.lilac.load_u8(ptr %in0, ptr %in1, ptr %out0) #0 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = getelementptr i8, ptr %0, i64 %1
  %3 = load i8, ptr %2, align 1
  store i8 %3, ptr %out0, align 1
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
