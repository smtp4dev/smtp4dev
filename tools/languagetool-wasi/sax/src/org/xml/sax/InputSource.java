package org.xml.sax;
import java.io.InputStream;
import java.io.Reader;
public class InputSource {
  private String publicId, systemId, encoding;
  private InputStream byteStream;
  private Reader characterStream;
  public InputSource() {}
  public InputSource(InputStream byteStream) { this.byteStream = byteStream; }
  public InputSource(Reader characterStream) { this.characterStream = characterStream; }
  public InputSource(String systemId) { this.systemId = systemId; }
  public void setPublicId(String publicId) { this.publicId = publicId; }
  public String getPublicId() { return publicId; }
  public void setSystemId(String systemId) { this.systemId = systemId; }
  public String getSystemId() { return systemId; }
  public void setEncoding(String encoding) { this.encoding = encoding; }
  public String getEncoding() { return encoding; }
  public void setByteStream(InputStream byteStream) { this.byteStream = byteStream; }
  public InputStream getByteStream() { return byteStream; }
  public void setCharacterStream(Reader characterStream) { this.characterStream = characterStream; }
  public Reader getCharacterStream() { return characterStream; }
}
