package cabi

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestNativeCacheFreshness(t *testing.T) {
	path := filepath.Join(t.TempDir(), "libMMA.so")
	if err := os.WriteFile(path, []byte("native"), 0o600); err != nil {
		t.Fatal(err)
	}

	if !nativeCacheIsFresh(path, time.Hour) {
		t.Fatal("new cache file must be fresh")
	}
	old := time.Now().Add(-2 * time.Hour)
	if err := os.Chtimes(path, old, old); err != nil {
		t.Fatal(err)
	}
	if nativeCacheIsFresh(path, time.Hour) {
		t.Fatal("old cache file must be stale")
	}
	if nativeCacheIsFresh(path, 0) {
		t.Fatal("zero maxAge must never be fresh")
	}
}
