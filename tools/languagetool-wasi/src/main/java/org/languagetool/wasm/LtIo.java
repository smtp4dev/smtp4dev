package org.languagetool.wasm;

import java.io.*;
import java.net.*;

public final class LtIo {
  private static boolean installed;

  private LtIo() {}

  public static synchronized void installFileUrlHandler() {
    if (installed) return;
    installed = true;
    try {
      URL.setURLStreamHandlerFactory(new URLStreamHandlerFactory() {
        @Override
        public URLStreamHandler createURLStreamHandler(String protocol) {
          if (!"file".equalsIgnoreCase(protocol)) return null;
          return new URLStreamHandler() {
            @Override
            protected URLConnection openConnection(final URL u) throws IOException {
              return new URLConnection(u) {
                @Override public void connect() {}
                @Override public InputStream getInputStream() throws IOException {
                  return new FileInputStream(u.getPath());
                }
                @Override public OutputStream getOutputStream() throws IOException {
                  return new FileOutputStream(u.getPath());
                }
              };
            }
          };
        }
      });
    } catch (Throwable ignored) {
      // fall back to the default handler
    }
  }

  public static String mapPath(String path) {
    String root = System.getProperty("lt.data.root", "/data");
    if (root.endsWith("/")) root = root.substring(0, root.length() - 1);
    if (path == null) return root;
    String p = path.replace('\\', '/');
    if (p.startsWith("/data/")) return root + p.substring(5);
    if (p.equals("/data")) return root;
    if (!p.startsWith("/")) p = "/" + p;
    return root + p;
  }

  public static File file(String path) {
    return new File(mapPath(path));
  }

  public static boolean exists(String path) {
    return file(path).isFile();
  }

  public static InputStream open(String path) {
    try {
      return new FileInputStream(file(path));
    } catch (IOException e) {
      throw new RuntimeException("Cannot open resource: " + mapPath(path), e);
    }
  }

  public static URL url(String path) {
    installFileUrlHandler();
    try {
      return new URL("file", "", mapPath(path));
    } catch (MalformedURLException e) {
      throw new RuntimeException(e);
    }
  }
}
