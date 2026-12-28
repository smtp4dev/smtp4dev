package org.osgi.util.tracker;
import org.osgi.framework.BundleContext;
import org.osgi.framework.Filter;
public class ServiceTracker {
  public ServiceTracker(BundleContext context, Filter filter, ServiceTrackerCustomizer customizer) {}
  public void open() {}
  public Object waitForService(long timeout) { return null; }
  public void close() {}
}
