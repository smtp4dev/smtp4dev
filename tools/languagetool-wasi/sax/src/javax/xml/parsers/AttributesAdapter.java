package javax.xml.parsers;
import org.xml.sax.Attributes;
import org.xmlpull.v1.XmlPullParser;
final class AttributesAdapter implements Attributes {
  private final XmlPullParser p;
  AttributesAdapter(XmlPullParser p) { this.p = p; }
  public int getLength() { return p.getAttributeCount(); }
  public String getURI(int i) { return p.getAttributeNamespace(i); }
  public String getLocalName(int i) { return p.getAttributeName(i); }
  public String getQName(int i) { String prefix = p.getAttributePrefix(i); String name = p.getAttributeName(i); return prefix == null || prefix.length() == 0 ? name : prefix + ":" + name; }
  public String getType(int i) { return p.getAttributeType(i); }
  public String getValue(int i) { return p.getAttributeValue(i); }
  public int getIndex(String uri, String localName) { for (int i=0;i<getLength();i++) if (eq(uri,getURI(i)) && eq(localName,getLocalName(i))) return i; return -1; }
  public int getIndex(String qName) { for (int i=0;i<getLength();i++) if (eq(qName,getQName(i)) || eq(qName,getLocalName(i))) return i; return -1; }
  public String getType(String uri, String localName) { int i=getIndex(uri,localName); return i<0?null:getType(i); }
  public String getType(String qName) { int i=getIndex(qName); return i<0?null:getType(i); }
  public String getValue(String uri, String localName) { int i=getIndex(uri,localName); return i<0?null:getValue(i); }
  public String getValue(String qName) { int i=getIndex(qName); return i<0?null:getValue(i); }
  private static boolean eq(String a, String b) { return a == null ? b == null : a.equals(b); }
}
