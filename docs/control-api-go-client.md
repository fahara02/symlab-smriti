# A small Go client of the control API

An example for hosts written in Go, binding to [control-api.md](control-api.md). It uses the
standard library only (Go 1.21 or newer). It is not built or tested in this repository; the
same exchanges are tested from Rust in `crates/smriti-api/tests/api.rs`.

What it shows:

- dialling the unix socket (Linux) or the loopback address from `api.address`;
- reading the token from its file, never from a flag or the environment;
- a fresh idempotency key per command, kept by the caller and sent again unchanged when a
  command must be repeated (a lost answer, a `retryable` error);
- the typed error, with its stable `code`;
- following the event stream from a stored cursor, and starting over from the status on
  `cursor_too_old`.

```go
// Package smriticlient is a minimal client of the Smriti control API, version 1.
package smriticlient

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"strconv"
	"strings"
	"time"
)

// Error codes a host usually acts on. The full closed set is in control-api.md, section 4.
const (
	CodeCursorTooOld = "cursor_too_old"
	CodeNotBuilt     = "not_built"
	CodePaused       = "paused"
	CodeBusy         = "busy"
)

// Error is the API's typed error.
type Error struct {
	Status    int             `json:"-"`
	Code      string          `json:"code"`
	Message   string          `json:"message"`
	Next      string          `json:"next"`
	Retryable bool            `json:"retryable"`
	Details   json.RawMessage `json:"details"`
}

func (e *Error) Error() string {
	return fmt.Sprintf("smriti: %s (HTTP %d): %s", e.Code, e.Status, e.Message)
}

// Client talks to one daemon.
type Client struct {
	http  *http.Client
	base  string
	token string
}

// NewUnix returns a client of the daemon listening on the unix socket at socketPath.
func NewUnix(socketPath, tokenFile string) (*Client, error) {
	token, err := readToken(tokenFile)
	if err != nil {
		return nil, err
	}
	transport := &http.Transport{
		DialContext: func(ctx context.Context, _, _ string) (net.Conn, error) {
			var dialer net.Dialer
			return dialer.DialContext(ctx, "unix", socketPath)
		},
		DisableKeepAlives: true, // the daemon closes after each answer
	}
	return newClient(transport, "http://smriti", token), nil
}

// NewLoopback returns a client of the daemon whose address is written in addressFile
// (<home>/api.address), for systems without unix sockets.
func NewLoopback(addressFile, tokenFile string) (*Client, error) {
	token, err := readToken(tokenFile)
	if err != nil {
		return nil, err
	}
	address, err := os.ReadFile(addressFile)
	if err != nil {
		return nil, fmt.Errorf("smriti: read address file: %w", err)
	}
	transport := &http.Transport{DisableKeepAlives: true}
	return newClient(transport, "http://"+strings.TrimSpace(string(address)), token), nil
}

func newClient(transport *http.Transport, base, token string) *Client {
	// The long poll waits up to 60 s; leave room above it.
	return &Client{http: &http.Client{Transport: transport, Timeout: 90 * time.Second}, base: base, token: token}
}

func readToken(path string) (string, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return "", fmt.Errorf("smriti: read token file: %w", err)
	}
	token := strings.TrimRight(string(data), "\r\n")
	if len(token) < 32 {
		return "", errors.New("smriti: the token file holds fewer than 32 bytes")
	}
	return token, nil
}

// NewKey returns a fresh idempotency key. Store it with the command before sending, so a
// command whose answer was lost is sent again with the same key.
func NewKey() (string, error) {
	raw := make([]byte, 16)
	if _, err := rand.Read(raw); err != nil {
		return "", err
	}
	return hex.EncodeToString(raw), nil
}

// do sends one request. in is marshalled to the JSON body (nil: no body); out receives the
// result (nil: ignored). A non-200 answer becomes *Error.
func (c *Client) do(ctx context.Context, method, path, key string, in, out any) error {
	var body io.Reader
	if in != nil {
		data, err := json.Marshal(in)
		if err != nil {
			return err
		}
		body = bytes.NewReader(data) // sets Content-Length, which the daemon requires
	}
	request, err := http.NewRequestWithContext(ctx, method, c.base+path, body)
	if err != nil {
		return err
	}
	request.Header.Set("Authorization", "Bearer "+c.token)
	if in != nil {
		request.Header.Set("Content-Type", "application/json")
	}
	if key != "" {
		request.Header.Set("Idempotency-Key", key)
	}
	response, err := c.http.Do(request)
	if err != nil {
		return err
	}
	defer response.Body.Close()
	data, err := io.ReadAll(io.LimitReader(response.Body, 64<<20))
	if err != nil {
		return err
	}
	if response.StatusCode != http.StatusOK {
		var wrapped struct {
			Error *Error `json:"error"`
		}
		if json.Unmarshal(data, &wrapped) != nil || wrapped.Error == nil {
			return &Error{Status: response.StatusCode, Code: "internal", Message: string(data)}
		}
		wrapped.Error.Status = response.StatusCode
		return wrapped.Error
	}
	if out == nil {
		return nil
	}
	return json.Unmarshal(data, out)
}

// Command sends a command with its key, and sends it again with the same key while the
// answer is lost or the error is retryable, at most six times in all.
func (c *Client) Command(ctx context.Context, path, key string, in, out any) error {
	if in == nil {
		in = struct{}{}
	}
	delay := 500 * time.Millisecond
	for attempt := 1; ; attempt++ {
		err := c.do(ctx, http.MethodPost, path, key, in, out)
		var apiError *Error
		if err == nil || attempt >= 6 || (errors.As(err, &apiError) && !apiError.Retryable) {
			return err
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(delay):
		}
		delay *= 2
	}
}

// Status is the part of GET /v1/status this example reads.
type Status struct {
	APIVersion string          `json:"api_version"`
	Stream     string          `json:"stream"`
	LastSeq    uint64          `json:"last_seq"`
	OldestSeq  uint64          `json:"oldest_seq"`
	State      string          `json:"state"`
	Features   map[string]bool `json:"features"`
}

// Status reads the daemon's status.
func (c *Client) Status(ctx context.Context) (Status, error) {
	var status Status
	err := c.do(ctx, http.MethodGet, "/v1/status", "", nil, &status)
	return status, err
}

// Copy is one copy of an object.
type Copy struct {
	Place     string  `json:"place"`
	State     string  `json:"state"`
	CheckedMs *uint64 `json:"checked_ms"`
	Counts    bool    `json:"counts"`
}

// OfferRequest is the body of POST /v1/offer.
type OfferRequest struct {
	Path   string            `json:"path"`
	SHA256 string            `json:"sha256,omitempty"`
	Labels map[string]string `json:"labels,omitempty"`
	Person string            `json:"person,omitempty"`
}

// OfferResult is its answer.
type OfferResult struct {
	Object     string `json:"object"`
	Outcome    string `json:"outcome"` // accepted, already_accepted, not_accepted
	Copies     []Copy `json:"copies"`
	LabelsKept bool   `json:"labels_kept"`
	AtSeq      uint64 `json:"at_seq"`
}

// Offer offers a file. key comes from NewKey and is kept by the caller until the answer.
func (c *Client) Offer(ctx context.Context, key string, offer OfferRequest) (OfferResult, error) {
	var result OfferResult
	err := c.Command(ctx, "/v1/offer", key, offer, &result)
	return result, err
}

// FetchItem is one object to copy back.
type FetchItem struct {
	Object      string `json:"object"`
	Destination string `json:"destination"`
}

// JobItem is one item's result.
type JobItem struct {
	Object      *string `json:"object"`
	Destination string  `json:"destination,omitempty"`
	Result      string  `json:"result"` // pending, sent, refused, failed, ...
	Reason      *string `json:"reason"`
	Attempts    uint32  `json:"attempts"`
}

// Job is a job as answered.
type Job struct {
	Job                 uint64    `json:"job"`
	Kind                string    `json:"kind"`
	State               string    `json:"state"` // queued, running, done, partly_failed, failed, cancelled
	ResumedAfterRestart bool      `json:"resumed_after_restart"`
	Items               []JobItem `json:"items"`
	Counts              struct {
		Sent    uint64 `json:"sent"`
		Refused uint64 `json:"refused"`
		Failed  uint64 `json:"failed"`
	} `json:"counts"`
}

// Final reports whether the job will never run again.
func (j Job) Final() bool {
	return j.State != "queued" && j.State != "running"
}

// Fetch queues a fetch job.
func (c *Client) Fetch(ctx context.Context, key string, items []FetchItem) (Job, error) {
	var job Job
	err := c.Command(ctx, "/v1/fetch", key, map[string]any{"items": items}, &job)
	return job, err
}

// Job reads a job.
func (c *Client) Job(ctx context.Context, number uint64) (Job, error) {
	var job Job
	err := c.do(ctx, http.MethodGet, "/v1/jobs/"+strconv.FormatUint(number, 10), "", nil, &job)
	return job, err
}

// Event is one event. Data depends on Kind; a host ignores kinds it does not know.
type Event struct {
	Seq  uint64          `json:"seq"`
	AtMs uint64          `json:"at_ms"`
	Kind string          `json:"kind"`
	Data json.RawMessage `json:"data"`
}

type eventPage struct {
	Stream    string  `json:"stream"`
	Events    []Event `json:"events"`
	LastSeq   uint64  `json:"last_seq"`
	OldestSeq uint64  `json:"oldest_seq"`
}

// Cursor is what a host stores between runs.
type Cursor struct {
	Stream string
	After  uint64
}

// Follow reads events after cursor until ctx ends. It calls handle for each event in order
// and save after each batch, with the cursor of the last event handled. It returns an *Error
// with code cursor_too_old when the cursor is no longer in the kept window or the stream
// changed: the host then reconciles from Status and Query and follows from Status.LastSeq.
func (c *Client) Follow(ctx context.Context, cursor Cursor, handle func(Event) error, save func(Cursor) error) error {
	for ctx.Err() == nil {
		var page eventPage
		path := "/v1/events?after=" + strconv.FormatUint(cursor.After, 10) + "&wait_ms=30000"
		if err := c.do(ctx, http.MethodGet, path, "", nil, &page); err != nil {
			return err
		}
		if cursor.Stream != "" && page.Stream != cursor.Stream {
			return &Error{Status: http.StatusGone, Code: CodeCursorTooOld, Message: "the event stream changed"}
		}
		cursor.Stream = page.Stream
		if len(page.Events) == 0 {
			continue
		}
		for _, event := range page.Events {
			if err := handle(event); err != nil {
				return err
			}
			cursor.After = event.Seq
		}
		if err := save(cursor); err != nil {
			return err
		}
	}
	return ctx.Err()
}
```

A host's loop with it:

```go
func run(ctx context.Context, client *smriticlient.Client, store CursorStore) error {
	for {
		cursor, found := store.Load()
		if !found {
			status, err := client.Status(ctx)
			if err != nil {
				return err
			}
			// Reconcile what the host shows from status and queries here, then follow on.
			cursor = smriticlient.Cursor{Stream: status.Stream, After: status.LastSeq}
		}
		err := client.Follow(ctx, cursor, handleEvent, store.Save)
		var apiError *smriticlient.Error
		if errors.As(err, &apiError) && apiError.Code == smriticlient.CodeCursorTooOld {
			store.Forget() // start again from the status
			continue
		}
		return err
	}
}
```

`CursorStore` and `handleEvent` are the host's own: the cursor must be stored in the same
transaction as whatever the host did with the events, so that a crash never skips one.
