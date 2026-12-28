package javax.xml.parsers;
import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.Reader;
import org.kxml2.io.KXmlParser;
import org.xml.sax.*;
import org.xml.sax.helpers.DefaultHandler;
import org.xmlpull.v1.XmlPullParser;

public abstract class SAXParser {
  public abstract XMLReader getXMLReader() throws SAXException;
  public void parse(InputStream is, DefaultHandler dh) throws SAXException, java.io.IOException { parse(new InputSource(is), dh); }
  public void parse(InputStream is, DefaultHandler dh, String systemId) throws SAXException, java.io.IOException { parse(new InputSource(is), dh); }
  public void parse(InputSource is, DefaultHandler dh) throws SAXException, java.io.IOException { getXMLReader().setContentHandler(dh); getXMLReader().parse(is); }
  public void parse(File f, DefaultHandler dh) throws SAXException, java.io.IOException { parse(new InputSource(new FileInputStream(f)), dh); }
  public void parse(String uri, DefaultHandler dh) throws SAXException, java.io.IOException { parse(new InputSource(new FileInputStream(uri)), dh); }
}
