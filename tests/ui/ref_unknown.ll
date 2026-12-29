; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

declare ptr @malloc(i64)

declare void @free(ptr)

; Function Attrs: noredzone
define void @.root.put(ptr %in0, ptr %in1) #0 {
entry:
  %tmp.1 = alloca ptr, align 8
  %tmp.2 = alloca i64, align 8
  %tmp.3 = alloca i8, align 1
  %0 = load ptr, ptr %in0, align 8
  store ptr %0, ptr %tmp.1, align 8
  store i64 0, ptr %tmp.2, align 8
  %1 = load i8, ptr %in1, align 1
  store i8 %1, ptr %tmp.3, align 1
  call void @.lilac.store_u8(ptr %tmp.1, ptr %tmp.2, ptr %tmp.3)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %tmp.4 = alloca ptr, align 8
  %tmp.5 = alloca i8, align 1
  %0 = call ptr @malloc(i64 8)
  %1 = ptrtoint ptr %0 to i64
  %2 = inttoptr i64 %1 to ptr
  store ptr %2, ptr %tmp.4, align 8
  store i8 42, ptr %tmp.5, align 1
  call void @.root.put(ptr %tmp.4, ptr %tmp.5)
  %3 = inttoptr i64 %1 to ptr
  call void @free(ptr %3)
  ret void
}

; Function Attrs: noredzone
define void @.lilac.store_u8(ptr %in0, ptr %in1, ptr %in2) #0 {
entry:
  %0 = load ptr, ptr %in0, align 8
  %1 = load i64, ptr %in1, align 8
  %2 = getelementptr i8, ptr %0, i64 %1
  %3 = load i8, ptr %in2, align 1
  store i8 %3, ptr %2, align 1
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
