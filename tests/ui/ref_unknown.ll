; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

declare ptr @malloc(i64)

declare void @free(ptr)

; Function Attrs: noredzone
define void @.root.put(ptr %in0, i8 %in1) #0 {
entry:
  call void @.lilac.store_u8(ptr %in0, i64 0, i8 %in1)
  ret void
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call ptr @malloc(i64 8)
  %1 = ptrtoint ptr %0 to i64
  %2 = inttoptr i64 %1 to ptr
  call void @.root.put(ptr %2, i8 42)
  %3 = inttoptr i64 %1 to ptr
  call void @free(ptr %3)
  ret void
}

; Function Attrs: noredzone
define void @.lilac.store_u8(ptr %in0, i64 %in1, i8 %in2) #0 {
entry:
  %0 = getelementptr i8, ptr %in0, i64 %in1
  store i8 %in2, ptr %0, align 1
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
