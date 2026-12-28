package javax.xml.parsers;
import javax.xml.validation.Schema;
public abstract class SAXParserFactory {
  private boolean validating;
  private boolean namespaceAware;
  private Schema schema;
  public static SAXParserFactory newInstance() {
    return new SAXParserFactory() {
      public SAXParser newSAXParser() { return new SaxParserImpl(isNamespaceAware()); }
      public void setFeature(String name, boolean value) {}
      public boolean getFeature(String name) { return false; }
    };
  }
  public void setValidating(boolean validating) { this.validating = validating; }
  public boolean isValidating() { return validating; }
  public void setNamespaceAware(boolean awareness) { this.namespaceAware = awareness; }
  public boolean isNamespaceAware() { return namespaceAware; }
  public abstract SAXParser newSAXParser() throws ParserConfigurationException;
  public void setFeature(String name, boolean value) {}
  public boolean getFeature(String name) { return false; }
  public void setSchema(Schema schema) { this.schema = schema; }
  public Schema getSchema() { return schema; }
}
