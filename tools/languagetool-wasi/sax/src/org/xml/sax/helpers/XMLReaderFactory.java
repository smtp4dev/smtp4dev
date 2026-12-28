package org.xml.sax.helpers;
import org.xml.sax.XMLReader;
public final class XMLReaderFactory {
  private XMLReaderFactory() {}
  public static XMLReader createXMLReader() throws org.xml.sax.SAXException {
    try { return javax.xml.parsers.SAXParserFactory.newInstance().newSAXParser().getXMLReader(); }
    catch (Exception e) { throw new org.xml.sax.SAXException(e.toString()); }
  }
  public static XMLReader createXMLReader(String className) throws org.xml.sax.SAXException { return createXMLReader(); }
}
