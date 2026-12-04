// kifune-peer is the transport side of Kifune's stats protocol.
package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"

	"github.com/tailscale/tailcat"
	"tailscale.com/types/key"
	"tailscale.com/types/logger"
)

const (
	statsPort = 47891
	request   = "kifune-stats/1\n"
	timeout   = 10 * time.Second
	maxExport = 64 * 1024 * 1024
)

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run(args []string) error {
	if len(args) < 2 || !filepath.IsAbs(args[1]) {
		return errors.New("expected a command and an absolute identity path")
	}
	identityPath := args[1]
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	switch args[0] {
	case "identity":
		if len(args) == 2 {
			return identity(ctx, identityPath)
		}
	case "serve":
		if (len(args) == 4 || len(args) == 5) && filepath.IsAbs(args[2]) && filepath.IsAbs(args[3]) {
			var environment []string
			if len(args) == 5 && filepath.IsAbs(args[4]) {
				var err error
				environment, err = exportEnvironment(args[4])
				if err != nil {
					return err
				}
			}
			return serve(ctx, identityPath, args[2], args[3], environment)
		}
	case "fetch":
		if len(args) == 2 {
			return fetch(ctx, identityPath)
		}
	case "peer-key":
		if len(args) == 2 {
			info, err := readAddress()
			if err != nil {
				return err
			}
			_, err = fmt.Fprintln(os.Stdout, info.ServerPublic.NodePublic.String())
			return err
		}
	}
	return errors.New("invalid peer helper command")
}

func loadIdentity(path string) (*tailcat.PrivateKey, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var identity tailcat.PrivateKey
	if json.Unmarshal(data, &identity) != nil || identity.Private.IsZero() ||
		identity.Public.ServerPublic.NodePublic != identity.Private.Public() ||
		identity.Public.PresharedKey.IsZero() || len(identity.Public.Region) != 1 ||
		identity.Public.Region[0] == nil {
		return nil, errors.New("invalid peer identity")
	}
	return &identity, nil
}

func identity(ctx context.Context, path string) error {
	id, err := loadIdentity(path)
	if errors.Is(err, os.ErrNotExist) {
		id, err = createIdentity(ctx, path)
	}
	if err != nil {
		return err
	}
	return json.NewEncoder(os.Stdout).Encode(struct {
		Address tailcat.Addr `json:"address"`
		Key     string       `json:"key"`
	}{id.Public.Addr(), id.Private.Public().String()})
}

func createIdentity(ctx context.Context, path string) (*tailcat.PrivateKey, error) {
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	id := tailcat.NewPrivateKey()
	server := &tailcat.Server{
		Key: id.Private, PresharedKey: id.Public.PresharedKey, Logf: logger.Discard,
		AllowClient: func(key.NodePublic) bool { return false },
	}
	if err := server.StartContext(ctx); err != nil {
		return nil, errors.New("could not select a peer relay")
	}
	defer server.Close()
	info, err := tailcat.ParseAddr(server.TailcatAddr())
	if err != nil {
		return nil, errors.New("could not encode peer address")
	}
	id.Public = info
	data, err := json.Marshal(id)
	if err != nil {
		return nil, err
	}
	file, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return nil, err
	}
	_, writeErr := file.Write(data)
	if err := errors.Join(writeErr, file.Close()); err != nil {
		os.Remove(path)
		return nil, err
	}
	return id, nil
}

func allowed(path string, peer key.NodePublic) bool {
	data, err := os.ReadFile(path)
	if err != nil {
		return false
	}
	var peers []struct {
		Key string `json:"key"`
	}
	if json.Unmarshal(data, &peers) != nil {
		return false
	}
	for _, entry := range peers {
		if entry.Key == peer.String() {
			return true
		}
	}
	return false
}

func exportEnvironment(path string) ([]string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var overrides map[string]string
	if err := json.Unmarshal(data, &overrides); err != nil {
		return nil, err
	}
	environment := os.Environ()
	for _, name := range []string{"KIFUNE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "APPDATA", "LOCALAPPDATA"} {
		if value, ok := overrides[name]; ok {
			environment = append(environment, name+"="+value)
		}
	}
	return environment, nil
}

func serve(ctx context.Context, identityPath, allowPath, exporter string, environment []string) error {
	id, err := loadIdentity(identityPath)
	if err != nil {
		return err
	}
	server := &tailcat.Server{
		Key: id.Private, PresharedKey: id.Public.PresharedKey,
		Region: id.Public.Region[0], Logf: logger.Discard,
		AllowClient: func(peer key.NodePublic) bool { return allowed(allowPath, peer) },
	}
	slot := make(chan struct{}, 2)
	server.OnTCP = func(port uint16) func(net.Conn) {
		if port != statsPort {
			return nil
		}
		return func(conn net.Conn) {
			defer conn.Close()
			select {
			case slot <- struct{}{}:
				defer func() { <-slot }()
			default:
				return
			}
			peer, ok := server.PeerKey(conn.RemoteAddr())
			if !ok {
				return
			}
			serveExport(ctx, conn, exporter, environment, func() bool { return allowed(allowPath, peer) })
		}
	}
	start, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	if err := server.StartContext(start); err != nil {
		return errors.New("could not start stats listener")
	}
	defer server.Close()
	<-ctx.Done()
	return nil
}

func serveExport(ctx context.Context, conn net.Conn, exporter string, environment []string, authorized func() bool) {
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	deadline, _ := ctx.Deadline()
	if conn.SetDeadline(deadline) != nil {
		return
	}
	payload := make([]byte, len(request))
	if _, err := io.ReadFull(conn, payload); err != nil || string(payload) != request || !authorized() {
		return
	}
	cmd := exec.CommandContext(ctx, exporter, "stats", "--export")
	hideWindow(cmd)
	cmd.Env = environment
	output := &boundedExport{limit: maxExport}
	cmd.Stdout = output
	if cmd.Run() != nil || output.buffer.Len() == 0 || !authorized() {
		return
	}
	var size [4]byte
	binary.BigEndian.PutUint32(size[:], uint32(output.buffer.Len()))
	if _, err := conn.Write(size[:]); err == nil {
		_, _ = conn.Write(output.buffer.Bytes())
	}
}

type boundedExport struct {
	buffer bytes.Buffer
	limit  int
}

func (b *boundedExport) Write(p []byte) (int, error) {
	if len(p) > b.limit-b.buffer.Len() {
		return 0, errors.New("stats export exceeds size limit")
	}
	return b.buffer.Write(p)
}

func fetch(ctx context.Context, identityPath string) error {
	id, err := loadIdentity(identityPath)
	if err != nil {
		return err
	}
	// The address contains a pre-shared key. Read it from stdin so it does
	// not show up in process arguments or command history.
	info, err := readAddress()
	if err != nil {
		return err
	}
	client := &tailcat.Client{Server: info.Addr(), Key: id.Private, Logf: logger.Discard}
	defer client.Close()
	ctx, cancel := context.WithTimeout(ctx, timeout)
	defer cancel()
	conn, err := client.DialTCPPort(ctx, statsPort)
	if err != nil {
		return errors.New("could not connect to stats peer")
	}
	defer conn.Close()
	deadline, _ := ctx.Deadline()
	if err := conn.SetDeadline(deadline); err != nil {
		return err
	}
	if _, err := io.WriteString(conn, request); err != nil {
		return err
	}
	var size [4]byte
	if _, err := io.ReadFull(conn, size[:]); err != nil {
		return errors.New("stats peer returned no export")
	}
	count := binary.BigEndian.Uint32(size[:])
	if count == 0 || count > maxExport {
		return errors.New("invalid stats export length")
	}
	if _, err := io.CopyN(os.Stdout, conn, int64(count)); err != nil {
		return errors.New("incomplete stats export")
	}
	return nil
}

func readAddress() (tailcat.ConnInfo, error) {
	var address string
	if err := json.NewDecoder(io.LimitReader(os.Stdin, 8192)).Decode(&address); err != nil {
		return tailcat.ConnInfo{}, errors.New("invalid peer address")
	}
	info, err := tailcat.ParseAddr(tailcat.Addr(address))
	if err != nil || info.ServerPublic.NodePublic.IsZero() || info.PresharedKey.IsZero() ||
		len(info.Region) != 1 || info.Region[0] == nil {
		return tailcat.ConnInfo{}, errors.New("invalid peer address")
	}
	return info, nil
}
