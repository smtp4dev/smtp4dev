package javax.xml.parsers;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.Reader;
import java.io.StringReader;
import java.util.HashMap;
import java.util.Map;
import org.kxml2.io.KXmlParser;
import org.xml.sax.*;
import org.xmlpull.v1.XmlPullParser;

final class SaxParserImpl extends SAXParser {
  private final SaxReaderImpl reader;

  SaxParserImpl(boolean namespaceAware) {
    reader = new SaxReaderImpl(namespaceAware);
  }

  public XMLReader getXMLReader() { return reader; }

  private static String readAll(Reader r) throws IOException {
    StringBuilder sb = new StringBuilder();
    char[] buf = new char[8192];
    int n;
    while ((n = r.read(buf)) > 0) sb.append(buf, 0, n);
    return sb.toString();
  }

  private static String readAll(InputStream in) throws IOException {
    ByteArrayOutputStream bos = new ByteArrayOutputStream();
    byte[] buf = new byte[8192];
    int n;
    while ((n = in.read(buf)) > 0) bos.write(buf, 0, n);
    return new String(bos.toByteArray(), "UTF-8");
  }

  private static String preprocess(String xml) {
    String src = xml;
    int dt = src.indexOf("<!DOCTYPE");
    Map<String, String> entities = new HashMap<>();
    if (dt >= 0) {
      int bracket = src.indexOf('[', dt);
      int gt = src.indexOf('>', dt);
      int end;
      if (bracket >= 0 && (gt < 0 || bracket < gt)) {
        int close = src.indexOf("]>", bracket);
        if (close < 0) close = src.indexOf(']', bracket);
        if (close >= 0) {
          String subset = src.substring(bracket + 1, close);
          int pos = 0;
          while (true) {
            int e = subset.indexOf("<!ENTITY", pos);
            if (e < 0) break;
            int i = e + 8;
            while (i < subset.length() && Character.isWhitespace(subset.charAt(i))) i++;
            int ns = i;
            while (i < subset.length() && !Character.isWhitespace(subset.charAt(i))) i++;
            String name = subset.substring(ns, i);
            while (i < subset.length() && Character.isWhitespace(subset.charAt(i))) i++;
            if (i < subset.length() && (subset.charAt(i) == '"' || subset.charAt(i) == '\'')) {
              char q = subset.charAt(i++);
              int vs = i;
              while (i < subset.length() && subset.charAt(i) != q) i++;
              if (i < subset.length()) {
                entities.put(name, subset.substring(vs, i));
                i++;
              }
            }
            pos = Math.max(i, e + 1);
          }
          end = close + 1;
          if (end < src.length() && src.charAt(end) == '>') end++;
          else {
            int g = src.indexOf('>', close);
            end = g >= 0 ? g + 1 : close + 1;
          }
        } else {
          end = gt >= 0 ? gt + 1 : src.length();
        }
      } else {
        end = gt >= 0 ? gt + 1 : src.length();
      }
      src = src.substring(0, dt) + src.substring(end);
    }
    if (!entities.isEmpty()) {
      for (int pass = 0; pass < 4; pass++) {
        boolean changed = false;
        for (Map.Entry<String, String> e : entities.entrySet()) {
          String ref = "&" + e.getKey() + ";";
          String val = e.getValue();
          for (Map.Entry<String, String> e2 : entities.entrySet()) {
            val = val.replace("&" + e2.getKey() + ";", e2.getValue());
          }
          if (src.contains(ref)) {
            src = src.replace(ref, val);
            changed = true;
          }
        }
        if (!changed) break;
      }
    }
    return src;
  }

  static final class SaxReaderImpl implements XMLReader {
    private ContentHandler contentHandler;
    private ErrorHandler errorHandler;
    private EntityResolver entityResolver;
    private boolean namespaces;

    SaxReaderImpl(boolean namespaces) { this.namespaces = namespaces; }

    public boolean getFeature(String name) { return false; }
    public void setFeature(String name, boolean value) {}
    public Object getProperty(String name) { return null; }
    public void setProperty(String name, Object value) {}
    public void setEntityResolver(EntityResolver resolver) { entityResolver = resolver; }
    public EntityResolver getEntityResolver() { return entityResolver; }
    public void setDTDHandler(DTDHandler handler) {}
    public DTDHandler getDTDHandler() { return null; }
    public void setContentHandler(ContentHandler handler) { contentHandler = handler; }
    public ContentHandler getContentHandler() { return contentHandler; }
    public void setErrorHandler(ErrorHandler handler) { errorHandler = handler; }
    public ErrorHandler getErrorHandler() { return errorHandler; }
    public void parse(String systemId) throws IOException, SAXException {
      parse(new InputSource(new java.io.FileInputStream(systemId)));
    }
    public void parse(InputSource input) throws IOException, SAXException {
      if (contentHandler == null) throw new SAXException("No content handler");
      KXmlParser parser = null;
      try {
        String text;
        if (input.getCharacterStream() != null) {
          text = readAll(input.getCharacterStream());
        } else if (input.getByteStream() != null) {
          text = readAll(input.getByteStream());
        } else if (input.getSystemId() != null) {
          text = readAll(new java.io.FileInputStream(input.getSystemId()));
        } else {
          throw new SAXException("Empty input source");
        }
        text = preprocess(text);
        parser = new KXmlParser();
        try { parser.setFeature(XmlPullParser.FEATURE_PROCESS_NAMESPACES, namespaces); } catch (Exception ignored) {}
        parser.setInput(new StringReader(text));
        final KXmlParser fp = parser;
        Locator locator = new Locator() {
          public String getPublicId() { return null; }
          public String getSystemId() { return null; }
          public int getLineNumber() { return fp.getLineNumber(); }
          public int getColumnNumber() { return fp.getColumnNumber(); }
        };
        contentHandler.setDocumentLocator(locator);
        contentHandler.startDocument();
        int event = parser.getEventType();
        while (event != XmlPullParser.END_DOCUMENT) {
          if (event == XmlPullParser.START_TAG) {
            String ns = parser.getNamespace();
            String name = parser.getName();
            String prefix = parser.getPrefix();
            contentHandler.startElement(ns == null ? "" : ns, name, prefix == null || prefix.length() == 0 ? name : prefix + ":" + name, new AttributesAdapter(parser));
          } else if (event == XmlPullParser.END_TAG) {
            String ns = parser.getNamespace();
            String name = parser.getName();
            String prefix = parser.getPrefix();
            contentHandler.endElement(ns == null ? "" : ns, name, prefix == null || prefix.length() == 0 ? name : prefix + ":" + name);
          } else if (event == XmlPullParser.TEXT || event == XmlPullParser.CDSECT || event == XmlPullParser.ENTITY_REF) {
            String textPart = parser.getText();
            if (textPart != null && textPart.length() > 0) {
              char[] chars = textPart.toCharArray();
              contentHandler.characters(chars, 0, chars.length);
            }
          }
          event = parser.next();
        }
        contentHandler.endDocument();
      } catch (SAXException e) {
        throw e;
      } catch (Exception e) {
        final int errLine = parser != null ? parser.getLineNumber() : -1;
        final int errCol = parser != null ? parser.getColumnNumber() : -1;
        SAXParseException spe = new SAXParseException(e.toString() + " [line " + errLine + ", col " + errCol + "]", new Locator() {
          public String getPublicId() { return null; }
          public String getSystemId() { return null; }
          public int getLineNumber() { return errLine; }
          public int getColumnNumber() { return errCol; }
        }, e);
        if (errorHandler != null) errorHandler.fatalError(spe);
        throw spe;
      }
    }
  }
}
