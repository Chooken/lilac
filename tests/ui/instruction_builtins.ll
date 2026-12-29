; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.lilac.memmove(ptr %0, ptr %1, i64 %2) #0 {
entry:
  call void @llvm.memmove.p0.p0.i64(ptr align 1 %0, ptr align 1 %1, i64 %2, i1 false)
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memmove.p0.p0.i64(ptr nocapture writeonly, ptr nocapture readonly, i64, i1 immarg) #1

; Function Attrs: noredzone
define void @.lilac.memset(ptr %0, i8 %1, i64 %2) #0 {
entry:
  call void @llvm.memset.p0.i64(ptr align 1 %0, i8 %1, i64 %2, i1 false)
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: write)
declare void @llvm.memset.p0.i64(ptr nocapture writeonly, i8, i64, i1 immarg) #2

; Function Attrs: cold noreturn nounwind memory(inaccessiblemem: write)
declare void @llvm.trap() #3

; Function Attrs: noredzone
define void @.lilac.abort() #0 {
entry:
  call void @llvm.trap()
  unreachable
}

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  %pair = alloca [16 x i8], align 8
  store i64 506097522914230528, ptr %pair, align 8
  %tmp.1.sroa.3.0.pair.sroa_idx = getelementptr inbounds i8, ptr %pair, i64 8
  store i64 0, ptr %tmp.1.sroa.3.0.pair.sroa_idx, align 8
  %0 = getelementptr i8, ptr %pair, i64 2
  call void @.lilac.memmove(ptr %0, ptr %pair, i64 8)
  call void @.lilac.memset(ptr %pair, i8 0, i64 8)
  %1 = ptrtoint ptr %pair to i64
  %2 = inttoptr i64 %1 to ptr
  %3 = ptrtoint ptr %2 to i64
  %4 = icmp ult i64 %3, %1
  %5 = zext i1 %4 to i8
  %6 = icmp ne i8 %5, 0
  br i1 %6, label %l.1, label %l.2

l.1:                                              ; preds = %entry
  call void @.lilac.abort()
  unreachable

l.2:                                              ; preds = %entry
  br label %l.3

l.3:                                              ; preds = %l.2
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
attributes #2 = { nocallback nofree nounwind willreturn memory(argmem: write) }
attributes #3 = { cold noreturn nounwind memory(inaccessiblemem: write) }
