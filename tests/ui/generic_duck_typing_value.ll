; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define i32 @Object.get(ptr %in0) #0 {
entry:
  %tmp.1.sroa.0.0.copyload = load i32, ptr %in0, align 4
  ret i32 %tmp.1.sroa.0.0.copyload
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %0 = call i32 @".root.gen[6Object]"(i32 2)
  ret void
}

; Function Attrs: noredzone
define i32 @".root.gen[6Object]"(i32 %in0) #0 {
entry:
  %value = alloca [4 x i8], align 4
  store i32 %in0, ptr %value, align 4
  %0 = call i32 @Object.get(ptr %value)
  ret i32 %0
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
