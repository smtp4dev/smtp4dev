package org.xml.sax;
public class SAXParseException extends SAXException {
  private final int line, column;
  public SAXParseException(String message, Locator locator) { super(message); this.line = locator == null ? -1 : locator.getLineNumber(); this.column = locator == null ? -1 : locator.getColumnNumber(); }
  public SAXParseException(String message, Locator locator, Exception e) { super(message, e); this.line = locator == null ? -1 : locator.getLineNumber(); this.column = locator == null ? -1 : locator.getColumnNumber(); }
  public SAXParseException(String message, String publicId, String systemId, int line, int column) { super(message); this.line = line; this.column = column; }
  public SAXParseException(String message, String publicId, String systemId, int line, int column, Exception e) { super(message, e); this.line = line; this.column = column; }
  public int getLineNumber() { return line; }
  public int getColumnNumber() { return column; }
  public String getPublicId() { return null; }
  public String getSystemId() { return null; }
}
