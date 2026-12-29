; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #0

; Function Attrs: noredzone
define void @.lilac.abort() #1 {
entry:
  call void @llvm.trap()
  unreachable
}

; Function Attrs: noredzone
define void @.root.one(ptr %in0, ptr %out0) #1 {
entry:
  store i32 0, ptr %out0, align 4
  %0 = load i32, ptr %in0, align 4
  %1 = add i32 %0, 1
  store i32 %1, ptr %out0, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.same(ptr %in0, ptr %out0) #1 {
entry:
  store i32 0, ptr %out0, align 4
  %0 = load i32, ptr %in0, align 4
  %1 = add i32 %0, 1
  store i32 %1, ptr %out0, align 4
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #1 {
entry:
  %tmp.1 = alloca i32, align 4
  store i32 0, ptr %tmp.1, align 4
  %tmp.3 = alloca i32, align 4
  %tmp.4 = alloca i32, align 4
  store i32 0, ptr %tmp.4, align 4
  %tmp.6 = alloca i32, align 4
  %0 = ptrtoint ptr @.root.one to i64
  %1 = ptrtoint ptr @.root.same to i64
  %2 = icmp eq i64 %0, %1
  %3 = zext i1 %2 to i8
  %4 = icmp ne i8 %3, 0
  br i1 %4, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  call void @.lilac.abort()
  unreachable

l.2:                                              ; preds = %entry
  br label %l.3

l.3:                                              ; preds = %l.2
  %5 = ptrtoint ptr @.root.one to i64
  %6 = icmp eq i64 %5, ptrtoint (ptr @.root.one to i64)
  %7 = zext i1 %6 to i8
  %8 = icmp eq i8 %7, 0
  %9 = zext i1 %8 to i8
  %10 = icmp ne i8 %9, 0
  br i1 %10, label %l.4, label %l.5

l.4:                                              ; preds = %l.3
  call void @.lilac.abort()
  unreachable

l.5:                                              ; preds = %l.3
  br label %l.6

l.6:                                              ; preds = %l.5
  store i32 1, ptr %tmp.3, align 4
  call void @.root.one(ptr %tmp.3, ptr %tmp.1)
  store i32 1, ptr %tmp.6, align 4
  call void @.root.same(ptr %tmp.6, ptr %tmp.4)
  %11 = load i32, ptr %tmp.1, align 4
  %12 = load i32, ptr %tmp.4, align 4
  %13 = icmp eq i32 %11, %12
  %14 = zext i1 %13 to i8
  %15 = icmp eq i8 %14, 0
  %16 = zext i1 %15 to i8
  %17 = icmp ne i8 %16, 0
  br i1 %17, label %l.7, label %l.8

l.7:                                              ; preds = %l.6
  call void @.lilac.abort()
  unreachable

l.8:                                              ; preds = %l.6
  br label %l.9

l.9:                                              ; preds = %l.8
  ret void
}

attributes #0 = { cold noreturn nounwind memory(inaccessiblemem: write) }
attributes #1 = { noredzone }
