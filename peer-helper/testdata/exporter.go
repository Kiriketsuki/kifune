// Synthetic exporter used by the packaged helper smoke test.
package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
)

func main() {
	if len(os.Args) != 3 || os.Args[1] != "stats" || os.Args[2] != "--export" {
		os.Exit(2)
	}
	requests := os.Getenv("KIFUNE_SMOKE_REQUESTS")
	if requests == "" {
		requests = filepath.Join(os.Getenv("KIFUNE_HOME"), "requests")
	}
	f, err := os.OpenFile(requests, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		panic(err)
	}
	if _, err := f.WriteString("export\n"); err != nil {
		panic(err)
	}
	if err := f.Close(); err != nil {
		panic(err)
	}
	executable, err := os.Executable()
	if err != nil {
		panic(err)
	}
	real := filepath.Join(filepath.Dir(executable), "kifune-real"+filepath.Ext(executable))
	if _, err := os.Stat(real); err == nil {
		cmd := exec.Command(real, os.Args[1:]...)
		cmd.Stdout = os.Stdout
		cmd.Stderr = os.Stderr
		if err := cmd.Run(); err != nil {
			panic(err)
		}
	} else {
		fmt.Println(`{"synthetic":true}`)
	}
}
