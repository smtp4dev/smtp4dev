package org.languagetool.rules.patterns;

public class RuleFilterCreator {

  public RuleFilter getFilter(String className) {
    if ("org.languagetool.rules.DateRangeChecker".equals(className)) {
      return new org.languagetool.rules.DateRangeChecker();
    }
    if ("org.languagetool.rules.en.DateCheckFilter".equals(className)) {
      return new org.languagetool.rules.en.DateCheckFilter();
    }
    if ("org.languagetool.rules.en.FutureDateFilter".equals(className)) {
      return new org.languagetool.rules.en.FutureDateFilter();
    }
    if ("org.languagetool.rules.en.NewYearDateFilter".equals(className)) {
      return new org.languagetool.rules.en.NewYearDateFilter();
    }
    if ("org.languagetool.rules.en.YMDDateCheckFilter".equals(className)) {
      return new org.languagetool.rules.en.YMDDateCheckFilter();
    }
    if ("org.languagetool.rules.en.YMDNewYearDateFilter".equals(className)) {
      return new org.languagetool.rules.en.YMDNewYearDateFilter();
    }
    if ("org.languagetool.rules.de.DateCheckFilter".equals(className)) {
      return new org.languagetool.rules.de.DateCheckFilter();
    }
    if ("org.languagetool.rules.de.FutureDateFilter".equals(className)) {
      return new org.languagetool.rules.de.FutureDateFilter();
    }
    if ("org.languagetool.rules.de.InsertCommaFilter".equals(className)) {
      return new org.languagetool.rules.de.InsertCommaFilter();
    }
    if ("org.languagetool.rules.de.NewYearDateFilter".equals(className)) {
      return new org.languagetool.rules.de.NewYearDateFilter();
    }
    if ("org.languagetool.rules.de.RecentYearFilter".equals(className)) {
      return new org.languagetool.rules.de.RecentYearFilter();
    }
    if ("org.languagetool.rules.de.UppercaseNounReadingFilter".equals(className)) {
      return new org.languagetool.rules.de.UppercaseNounReadingFilter();
    }
    if ("org.languagetool.rules.de.YMDDateCheckFilter".equals(className)) {
      return new org.languagetool.rules.de.YMDDateCheckFilter();
    }
    if ("org.languagetool.rules.de.YMDNewYearDateFilter".equals(className)) {
      return new org.languagetool.rules.de.YMDNewYearDateFilter();
    }
    if ("org.languagetool.rules.en.EnglishPartialPosTagFilter".equals(className)) {
      return new org.languagetool.rules.en.EnglishPartialPosTagFilter();
    }
    if ("org.languagetool.rules.en.NoDisambiguationEnglishPartialPosTagFilter".equals(className)) {
      return new org.languagetool.rules.en.NoDisambiguationEnglishPartialPosTagFilter();
    }
    if ("org.languagetool.rules.ShortenedYearRangeChecker".equals(className)) {
      return new org.languagetool.rules.ShortenedYearRangeChecker();
    }
    throw new RuntimeException("Could not find filter class: '" + className + "'");
  }
}
