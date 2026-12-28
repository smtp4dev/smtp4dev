package org.teavm.classlib.java.util;

import java.io.BufferedReader;
import java.io.Closeable;
import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.util.NoSuchElementException;

public final class TScanner implements Closeable {
    private final BufferedReader reader;
    private String nextLine;
    private boolean loaded;

    public TScanner(InputStream source) {
        this(source, "UTF-8");
    }

    public TScanner(InputStream source, String charsetName) {
        if (source == null) throw new NullPointerException("source");
        try {
            this.reader = new BufferedReader(new InputStreamReader(source, charsetName));
        } catch (IOException e) {
            throw new RuntimeException(e);
        }
    }

    private void ensure() {
        if (loaded) return;
        try {
            nextLine = reader.readLine();
        } catch (IOException e) {
            throw new RuntimeException(e);
        }
        loaded = true;
    }

    public boolean hasNextLine() {
        ensure();
        return nextLine != null;
    }

    public String nextLine() {
        ensure();
        if (nextLine == null) throw new NoSuchElementException();
        String result = nextLine;
        loaded = false;
        nextLine = null;
        return result;
    }

    public boolean hasNext() {
        ensure();
        return nextLine != null;
    }

    public void close() {
        try {
            reader.close();
        } catch (IOException ignored) {
        }
    }
}
