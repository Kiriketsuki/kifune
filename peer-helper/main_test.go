package main

import (
	"io"
	"strings"
	"testing"
)

func TestExportLimitAppliesThroughCopy(t *testing.T) {
	type readerOnly struct{ io.Reader }
	out := &boundedExport{limit: 3}
	if _, err := io.Copy(out, readerOnly{strings.NewReader("long")}); err == nil {
		t.Fatal("oversized export was accepted")
	}
	if out.buffer.Len() > 3 {
		t.Fatal("buffer grew past the export limit")
	}
}
