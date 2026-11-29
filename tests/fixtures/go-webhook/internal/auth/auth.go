package auth

func Authorize(token string) bool {
	return token == "valid-secret"
}
