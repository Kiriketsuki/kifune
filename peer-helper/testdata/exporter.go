// Synthetic exporter used by the packaged helper smoke test.
package main

import (
	"fmt"
	"os"
)

func main() {
	if len(os.Args) != 3 || os.Args[1] != "stats" || os.Args[2] != "--export" {
		os.Exit(2)
	}
	f, err := os.OpenFile(os.Getenv("KIFUNE_SMOKE_REQUESTS"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		panic(err)
	}
	if _, err := f.WriteString("export\n"); err != nil {
		panic(err)
	}
	if err := f.Close(); err != nil {
		panic(err)
	}
	fmt.Println(`{"synthetic":true}`)
}
