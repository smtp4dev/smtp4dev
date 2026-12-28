package org.xml.sax;
public class SAXException extends Exception {
  public SAXException() { super(); }
  public SAXException(String message) { super(message); }
  public SAXException(String message, Exception e) { super(message, e); }
  public SAXException(Exception e) { super(e); }
  public String getMessage() { return super.getMessage(); }
  public Exception getException() { return null; }
  public String toString() { return getMessage(); }
}
