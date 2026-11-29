package auth

import "testing"

func TestAuthRegression(t *testing.T) {
	if !Authorize("valid-secret") {
		t.Fatal("expected valid-secret to authorize")
	}
	if Authorize("wrong") {
		t.Fatal("expected wrong token to be rejected")
	}
}
