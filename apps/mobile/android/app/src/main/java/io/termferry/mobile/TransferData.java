package io.termferry.mobile;

import java.io.IOException;
import java.io.InputStream;
import java.io.InterruptedIOException;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.function.BooleanSupplier;

/** Bounds apply to bytes actually read, even when a provider reports a smaller size. */
final class TransferData {
    static final long MAX_BYTES = 128L * 1024 * 1024;

    static final class LimitExceeded extends IOException {}

    static boolean validName(String name) {
        return name != null && !name.trim().isEmpty() && !name.equals(".") && !name.equals("..")
            && !name.contains("/") && !name.contains("\\") && name.length() <= 255
            && name.getBytes(StandardCharsets.UTF_8).length <= 255
            && name.codePoints().noneMatch(c -> Character.isISOControl(c)
                || (c >= 0x202a && c <= 0x202e) || (c >= 0x2066 && c <= 0x2069));
    }

    static long copy(InputStream source, OutputStream destination, BooleanSupplier cancelled)
            throws IOException {
        byte[] buffer = new byte[64 * 1024];
        long total = 0;
        while (!cancelled.getAsBoolean()) {
            int n = source.read(buffer);
            if (n < 0) return total;
            if (n == 0) throw new IOException();
            if (cancelled.getAsBoolean()) break;
            total += n;
            if (total > MAX_BYTES) throw new LimitExceeded();
            destination.write(buffer, 0, n);
        }
        throw new InterruptedIOException();
    }
}
