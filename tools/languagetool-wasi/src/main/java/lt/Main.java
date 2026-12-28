package lt;

import java.io.ByteArrayOutputStream;
import java.io.FileInputStream;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import org.languagetool.JLanguageTool;
import org.languagetool.Language;
import org.languagetool.Languages;
import org.languagetool.rules.RuleMatch;
import org.languagetool.wasm.LtIo;

public class Main {
  private static String esc(String s) {
    if (s == null) return "";
    StringBuilder b = new StringBuilder(s.length() + 16);
    for (int i = 0; i < s.length(); i++) {
      char c = s.charAt(i);
      switch (c) {
        case '"': b.append("\\\""); break;
        case '\\': b.append("\\\\"); break;
        case '\n': b.append("\\n"); break;
        case '\r': b.append("\\r"); break;
        case '\t': b.append("\\t"); break;
        default:
          if (c < 0x20) {
            b.append("\\u");
            String h = Integer.toHexString(c);
            for (int j = h.length(); j < 4; j++) b.append('0');
            b.append(h);
          } else {
            b.append(c);
          }
      }
    }
    return b.toString();
  }

  public static void main(String[] args) {
    LtIo.installFileUrlHandler();
    String lang = "en";
    String textArg = null;
    String inputFile = null;
    for (int i = 0; i < args.length; i++) {
      if ("--lang".equals(args[i]) && i + 1 < args.length) {
        lang = args[++i];
      } else if ("--text".equals(args[i]) && i + 1 < args.length) {
        textArg = args[++i];
      } else if ("--input".equals(args[i]) && i + 1 < args.length) {
        inputFile = args[++i];
      }
    }
    try {
      Language language = Languages.getLanguageForShortCode(lang);
      JLanguageTool tool = new JLanguageTool(language);
      String text = textArg;
      if (text == null && inputFile != null) {
        InputStream in = new FileInputStream(inputFile);
        try {
          ByteArrayOutputStream bos = new ByteArrayOutputStream();
          byte[] buf = new byte[8192];
          int n;
          while ((n = in.read(buf)) > 0) bos.write(buf, 0, n);
          text = new String(bos.toByteArray(), StandardCharsets.UTF_8);
        } finally {
          in.close();
        }
      }
      if (text == null) text = "";
      List<RuleMatch> matches = tool.check(text);
      StringBuilder out = new StringBuilder();
      out.append("{\"status\":\"complete\",\"error\":null,\"lints\":[");
      boolean first = true;
      for (RuleMatch m : matches) {
        if (!first) out.append(',');
        first = false;
        out.append("{\"message\":\"").append(esc(m.getMessage()));
        out.append("\",\"kind\":\"Grammar\",\"problem_text\":\"");
        String covered = text.substring(Math.max(0, Math.min(m.getFromPos(), text.length())),
                                        Math.max(0, Math.min(m.getToPos(), text.length())));
        out.append(esc(covered));
        out.append("\",\"suggestions\":[");
        List<String> suggestions = m.getSuggestedReplacements();
        boolean fs = true;
        if (suggestions != null) {
          for (String sug : suggestions) {
            if (!fs) out.append(',');
            fs = false;
            out.append('"').append(esc(sug)).append('"');
          }
        }
        out.append("],\"start\":").append(m.getFromPos());
        out.append(",\"end\":").append(m.getToPos());
        out.append(",\"code\":\"").append(esc(m.getRule().getId())).append("\"}");
      }
      out.append("],\"count\":").append(matches.size()).append('}');
      System.out.println(out.toString());
    } catch (Throwable t) {
      StringBuilder out = new StringBuilder();
      out.append("{\"status\":\"failed\",\"error\":\"").append(esc(t.toString())).append("\",\"lints\":[],\"count\":0}");
      System.out.println(out.toString());
      t.printStackTrace(System.out);
    }
  }
}
