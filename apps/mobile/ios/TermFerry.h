// UTF-8 JSON. Each response must be released by the same Rust library.
char * _Nullable tf_request(const char * _Nonnull json);
// Private to the device vault. Its response contains an OpenSSH private key.
char * _Nullable tf_identity(const char * _Nonnull json);
// Private to the native host. Strip sign-in URLs and recovery codes before replying.
char * _Nullable tf_sync(const char * _Nonnull json);
void tf_free(char * _Nonnull response);
