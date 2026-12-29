; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

@.root.count = internal global [4 x i8] c"\02\00\00\00", align 4
@.root.TABLE = internal global <{ ptr, ptr }> <{ ptr @.root.add, ptr @.root.total }>, align 8
@.root.sink = internal global <{ ptr, ptr }> <{ ptr @.root.count, ptr @.root.TABLE }>, align 8

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #0

; Function Attrs: noredzone
define void @.lilac.abort() #1 {
entry:
  call void @llvm.trap()
  unreachable
}

; Function Attrs: noredzone
define void @.root.add(ptr %in0, ptr %in1) #1 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i32, ptr %0, align 4
  %2 = load i32, ptr %in1, align 4
  %3 = add i32 %1, %2
  store i32 %3, ptr %0, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.total(ptr %in0, ptr %out0) #1 {
entry:
  store i32 0, ptr %out0, align 4
  %0 = load ptr, ptr %in0, align 8
  %1 = load i32, ptr %0, align 4
  store i32 %1, ptr %out0, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %tmp.5 = alloca ptr, align 8
  %tmp.6 = alloca i32, align 4
  %tmp.7 = alloca i32, align 4
  store i32 0, ptr %tmp.7, align 4
  %tmp.12 = alloca ptr, align 8
  %0 = getelementptr inbounds i8, ptr @.root.sink, i64 8
  %1 = load ptr, ptr %0, align 8
  %2 = load ptr, ptr %1, align 8
  %3 = load ptr, ptr @.root.sink, align 8
  store ptr %3, ptr %tmp.5, align 8
  store i32 3, ptr %tmp.6, align 4
  call void %2(ptr %tmp.5, ptr %tmp.6)
  %4 = getelementptr inbounds i8, ptr @.root.sink, i64 8
  %5 = load ptr, ptr %4, align 8
  %6 = getelementptr inbounds i8, ptr %5, i64 8
  %7 = load ptr, ptr %6, align 8
  %8 = load ptr, ptr @.root.sink, align 8
  store ptr %8, ptr %tmp.12, align 8
  call void %7(ptr %tmp.12, ptr %tmp.7)
  %9 = load i32, ptr %tmp.7, align 4
  %10 = icmp eq i32 %9, 5
  %11 = zext i1 %10 to i8
  %12 = icmp eq i8 %11, 0
  %13 = zext i1 %12 to i8
  %14 = icmp ne i8 %13, 0
  br i1 %14, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  call void @.lilac.abort()
  unreachable

l.2:                                              ; preds = %entry
  br label %l.3

l.3:                                              ; preds = %l.2
  ret void
}

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
