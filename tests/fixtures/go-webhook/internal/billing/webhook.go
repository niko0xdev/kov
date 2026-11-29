package billing

import (
	"context"
	"errors"
	"sync"
)

type Store struct {
	mu  sync.Mutex
	txs map[string]int
}

func NewStore() *Store {
	return &Store{txs: make(map[string]int)}
}

func (s *Store) Count(key string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.txs[key]
}

// HandleWebhook processes a payment webhook.
// Seeded baseline bug: ignores idempotencyKey and context cancellation!
func (s *Store) HandleWebhook(ctx context.Context, idempotencyKey string) error {
	if ctx == nil {
		return errors.New("nil context")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.txs[idempotencyKey]++
	return nil
}
