; ModuleID = 'lilac'
source_filename = "lilac"
target datalayout = "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128"
target triple = "x86_64-unknown-none"

; Function Attrs: noredzone
define void @.root.main() #0 {
entry:
  br label %l.3

l.3:                                              ; preds = %entry
  %0 = icmp eq i8 0, 0
  %1 = zext i1 %0 to i8
  %2 = icmp ne i8 %1, 0
  br i1 %2, label %l.4, label %l.5

l.4:                                              ; preds = %l.3
  br label %l.1

l.5:                                              ; preds = %l.3
  %3 = icmp eq i8 0, 1
  %4 = zext i1 %3 to i8
  %5 = icmp ne i8 %4, 0
  br i1 %5, label %l.6, label %l.2

l.6:                                              ; preds = %l.5
  br label %l.1

l.2:                                              ; preds = %l.5
  br label %l.1

l.1:                                              ; preds = %l.2, %l.6, %l.4
  ret void
}

; Function Attrs: nocallback nofree nounwind willreturn memory(argmem: readwrite)
declare void @llvm.memcpy.p0.p0.i64(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, i64, i1 immarg) #1

attributes #0 = { noredzone }
attributes #1 = { nocallback nofree nounwind willreturn memory(argmem: readwrite) }
