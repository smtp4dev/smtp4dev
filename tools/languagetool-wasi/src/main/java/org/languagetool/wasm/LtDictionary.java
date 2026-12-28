package org.languagetool.wasm;

import java.io.InputStream;
import org.languagetool.JLanguageTool;
import org.languagetool.databroker.ResourceDataBroker;
import morfologik.stemming.Dictionary;

public final class LtDictionary {
  private LtDictionary() {}

  public static Dictionary read(String resourcePath) {
    String infoPath = resourcePath.endsWith(".dict")
        ? resourcePath.substring(0, resourcePath.length() - 5) + ".info"
        : resourcePath + ".info";
    ResourceDataBroker broker = JLanguageTool.getDataBroker();
    try (InputStream dict = broker.getFromResourceDirAsStream(resourcePath);
         InputStream info = broker.getFromResourceDirAsStream(infoPath)) {
      Dictionary d = Dictionary.read(dict, info);
      return d;
    } catch (java.io.IOException e) {
      throw new RuntimeException("Could not load dictionary " + resourcePath, e);
    }
  }
}
