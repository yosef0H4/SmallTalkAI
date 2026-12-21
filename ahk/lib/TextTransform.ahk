SmallTalkAITransformTranscript(text, removePunctuation := false, lowercaseOutput := false, capitalizeI := true) {
    if removePunctuation
        text := RegExReplace(text, "\p{P}", "")
    if lowercaseOutput
        text := StrLower(text)
    if lowercaseOutput && capitalizeI
        text := RegExReplace(text, "(?<![\p{L}\p{N}_])i(?![\p{L}\p{N}_])", "I")
    return text
}

SmallTalkAIFinalDeliveryPayload(text, trailingSpace) {
    return text != "" && trailingSpace ? text . " " : text
}
