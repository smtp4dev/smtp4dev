package org.apache.commons.logging;

public abstract class LogFactory {
  private static final Log NOOP = new Log() {
    public boolean isTraceEnabled() { return false; }
    public boolean isDebugEnabled() { return false; }
    public boolean isInfoEnabled() { return false; }
    public boolean isWarnEnabled() { return false; }
    public boolean isErrorEnabled() { return false; }
    public void trace(Object message) {}
    public void trace(Object message, Throwable t) {}
    public void debug(Object message) {}
    public void debug(Object message, Throwable t) {}
    public void info(Object message) {}
    public void info(Object message, Throwable t) {}
    public void warn(Object message) {}
    public void warn(Object message, Throwable t) {}
    public void error(Object message) {}
    public void error(Object message, Throwable t) {}
  };
  public static Log getLog(Class<?> clazz) { return NOOP; }
  public static Log getLog(String name) { return NOOP; }
}
