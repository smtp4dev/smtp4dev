package javax.xml.validation;
import javax.xml.transform.Source;
public abstract class SchemaFactory {
  public static SchemaFactory newInstance(String schemaLanguage) { return new SchemaFactory() { public Schema newSchema(Source[] schemas) { return null; } }; }
  public abstract Schema newSchema(Source[] schemas) throws org.xml.sax.SAXException;
}
