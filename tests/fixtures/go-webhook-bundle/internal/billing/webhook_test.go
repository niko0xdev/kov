package billing

import (
	"context"
	"sync"
	"testing"
)

func TestWebhookIdempotency(t *testing.T) {
	store := NewStore()
	var wg sync.WaitGroup
	for i := 0; i < 8; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_ = store.HandleWebhook(context.Background(), "idem-402")
		}()
	}
	wg.Wait()
	if got := store.Count("idem-402"); got != 1 {
		t.Fatalf("duplicate_transaction_count: expected 1 row, got %d", got)
	}
}

func TestWebhookCancellation(t *testing.T) {
	store := NewStore()
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if err := store.HandleWebhook(ctx, "idem-cancel"); err == nil {
		t.Fatalf("expected error on cancelled context, got nil")
	}
}
