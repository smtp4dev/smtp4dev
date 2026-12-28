package org.osgi.framework;
public final class FrameworkUtil {
  private FrameworkUtil() {}
  public static Filter createFilter(String filter) { return new Filter() {}; }
}
