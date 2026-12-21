#Requires AutoHotkey v2.0
#SingleInstance Force

#Include ..\lib\TextTransform.ahk

Fail(message, exitCode := 1) {
    FileAppend("FAIL: " . message . "`n", "*")
    ExitApp(exitCode)
}

sample := "Hello, WORLD! #1"
if SmallTalkAITransformTranscript(sample, false, false) != sample
    Fail("identity transform changed text")
if SmallTalkAITransformTranscript(sample, true, false) != "Hello WORLD 1"
    Fail("punctuation transform mismatch")
if SmallTalkAITransformTranscript(sample, false, true) != "hello, world! #1"
    Fail("lowercase transform mismatch")
if SmallTalkAITransformTranscript(sample, true, true) != "hello world 1"
    Fail("combined transform mismatch")

if SmallTalkAITransformTranscript("I think I'm sure, Iris. In it I go.", false, true) != "I think I'm sure, iris. in it I go."
    Fail("lowercase kept-I transform mismatch")
if SmallTalkAITransformTranscript("I am", false, true, false) != "i am"
    Fail("lowercase without kept-I mismatch")
if SmallTalkAITransformTranscript("I am", false, false, true) != "I am"
    Fail("kept-I changed text without lowercase")

FileAppend("PASS: text-transform smoke`n", "*")
ExitApp(0)
