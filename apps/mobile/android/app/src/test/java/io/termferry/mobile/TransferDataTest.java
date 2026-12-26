package io.termferry.mobile;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.InterruptedIOException;
import java.io.OutputStream;
import java.util.Random;

import static org.junit.Assert.*;

public class TransferDataTest {
    @Test public void onlyLeafNamesAreSuggested() {
        assertTrue(TransferData.validName("资料 2026-'报价'.txt"));
        for (String name : new String[] {null, "", " ", ".", "..", "../credentials", "a\\b",
                "a\nb", "a\u202eb", "a\u0000b", "文".repeat(86)}) {
            assertFalse(TransferData.validName(name));
        }
    }

    @Test public void binaryAndEmptyDocumentsRoundTrip() throws Exception {
        for (int length : new int[] {0, 1, 65536, 196613}) {
            byte[] bytes = new byte[length];
            new Random(9).nextBytes(bytes);
            ByteArrayOutputStream destination = new ByteArrayOutputStream();
            long total = TransferData.copy(new ByteArrayInputStream(bytes), destination, () -> false);
            assertEquals(length, total);
            assertArrayEquals(bytes, destination.toByteArray());
        }
    }

    @Test public void cancelledCopyStopsBeforeNextBlock() {
        ByteArrayOutputStream destination = new ByteArrayOutputStream();
        assertThrows(InterruptedIOException.class,
            () -> TransferData.copy(new ByteArrayInputStream(new byte[65537]), destination,
                () -> destination.size() != 0));
        assertEquals(65536, destination.size());
    }

    @Test public void unknownLengthCannotExceedLimit() throws Exception {
        assertEquals(TransferData.MAX_BYTES, TransferData.copy(
            source(TransferData.MAX_BYTES), OutputStream.nullOutputStream(), () -> false));
        assertThrows(TransferData.LimitExceeded.class, () -> TransferData.copy(
            source(TransferData.MAX_BYTES + 1), OutputStream.nullOutputStream(), () -> false));
    }

    private static InputStream source(long size) {
        return new InputStream() {
            private long remaining = size;
            @Override public int read() { throw new AssertionError(); }
            @Override public int read(byte[] buffer, int offset, int length) {
                if (remaining == 0) return -1;
                int count = (int) Math.min(length, remaining);
                remaining -= count;
                return count;
            }
        };
    }
}
