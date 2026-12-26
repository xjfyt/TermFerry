// UTF-8 JSON. Each response must be released by the same Rust library.
char * _Nullable tf_request(const char * _Nonnull json);
void tf_free(char * _Nonnull response);
