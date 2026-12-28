package org.languagetool;

import java.util.Locale;
import java.util.MissingResourceException;
import java.util.ResourceBundle;

import static org.languagetool.JLanguageTool.MESSAGE_BUNDLE;

final class ResourceBundleTools {
  private ResourceBundleTools() {
  }

  public static ResourceBundle getMessageBundle() {
    try {
      ResourceBundle bundle = ResourceBundle.getBundle(MESSAGE_BUNDLE, Locale.ENGLISH);
      return new ResourceBundleWithFallback(bundle, bundle);
    } catch (MissingResourceException e) {
      return ResourceBundle.getBundle(MESSAGE_BUNDLE, Locale.ENGLISH);
    }
  }

  static ResourceBundle getMessageBundle(Language lang) {
    try {
      String code = lang.getShortCode();
      ResourceBundle bundle;
      if ("en".equals(code) || "de".equals(code) || "es".equals(code)) {
        bundle = ResourceBundle.getBundle(MESSAGE_BUNDLE, new Locale(code));
      } else {
        bundle = ResourceBundle.getBundle(MESSAGE_BUNDLE, Locale.ENGLISH);
      }
      ResourceBundle fallbackBundle = ResourceBundle.getBundle(MESSAGE_BUNDLE, Locale.ENGLISH);
      return new ResourceBundleWithFallback(bundle, fallbackBundle);
    } catch (MissingResourceException e) {
      return ResourceBundle.getBundle(MESSAGE_BUNDLE, Locale.ENGLISH);
    }
  }
}
