import type { Metadata } from "next"
import { notFound } from "next/navigation"
import { ViewTransition } from "react"
import { isLocale } from "@/lib/i18n"
import { latest } from "@/lib/releases"
import { faqJsonLd, pageMetadata, siteUrl } from "@/lib/seo"
import { HomeContent } from "@/components/home-content"

const homeCopy = {
  en: {
    title: "Free Open-Source Dictation Software for Mac & Windows | VoicePaste",
    description:
      "Press a shortcut, speak, and VoicePaste pastes the text into any app. Download a local model for offline speech recognition or use your own API key. Free, open source (MIT), and under 20 MB to install.",
    features: [
      "Global-shortcut voice input in any app",
      "Online or local speech recognition, including offline models",
      "Translation and polishing with your own language model",
      "Hotwords for names, products, and technical terms",
      "Free and open source (MIT)",
    ],
  },
  zh: {
    title: "免费开源的电脑语音输入工具，支持 Windows 和 Mac | VoicePaste",
    description:
      "VoicePaste 是免费开源的电脑语音输入工具，安装包不到 20 MB。按快捷键说话，文字直接粘贴到当前应用；可下载本地模型离线识别，支持中英混说、热词与润色，是免费开源的 Typeless 替代。",
    features: [
      "全局快捷键在任意应用内语音输入",
      "在线或本地语音识别，支持完全离线",
      "用自己的大语言模型翻译与润色",
      "人名、产品名与技术术语热词优化",
      "免费开源",
    ],
  },
} as const

type Props = { params: Promise<{ lang: string }> }
export async function generateMetadata({ params }: Props): Promise<Metadata> {
  const { lang } = await params
  if (!isLocale(lang)) notFound()
  return pageMetadata(
    lang,
    "",
    homeCopy[lang].title,
    homeCopy[lang].description,
    { brandedTitle: true }
  )
}
export default async function Home({ params }: Props) {
  const { lang } = await params
  if (!isLocale(lang)) notFound()
  const structuredData = {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "VoicePaste",
    url: new URL(`/${lang}`, siteUrl).toString(),
    description: homeCopy[lang].description,
    inLanguage: lang === "zh" ? "zh-CN" : "en",
    operatingSystem: "macOS, Windows",
    applicationCategory: "UtilitiesApplication",
    isAccessibleForFree: true,
    softwareVersion: latest.version.replace(/^v/, ""),
    dateModified: latest.date,
    downloadUrl: `${siteUrl}/${lang}/downloads`,
    featureList: homeCopy[lang].features,
    screenshot: `${siteUrl}/assets/demo-${lang}-poster.jpg`,
    offers: {
      "@type": "Offer",
      price: "0",
      priceCurrency: "USD",
    },
    author: {
      "@type": "Organization",
      name: "VoicePaste",
      url: siteUrl,
      logo: `${siteUrl}/favicon.ico`,
      sameAs: ["https://github.com/that-yolanda/voicepaste"],
    },
    sameAs: ["https://github.com/that-yolanda/voicepaste"],
  }
  // VideoObject ties the home-page demo video to a watch page so video
  // search indexes it with a title and thumbnail instead of treating
  // the bare mp4 URL as an empty page.
  const videoStructuredData = {
    "@context": "https://schema.org",
    "@type": "VideoObject",
    name:
      lang === "zh" ? "VoicePaste 语音输入演示" : "VoicePaste voice input demo",
    description:
      lang === "zh"
        ? "演示如何用全局快捷键语音输入，并用模板翻译与润色文本。"
        : "A demo of dictating with a global shortcut and polishing text with templates.",
    thumbnailUrl: [`${siteUrl}/assets/demo-${lang}-poster.jpg`],
    uploadDate: latest.date,
    contentUrl: `${siteUrl}/assets/demo-${lang}.mp4`,
    embedUrl: `${siteUrl}/${lang}`,
  }

  return (
    <>
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{ __html: JSON.stringify(structuredData) }}
      />
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{
          __html: JSON.stringify(videoStructuredData),
        }}
      />
      <script
        type="application/ld+json"
        dangerouslySetInnerHTML={{
          __html: JSON.stringify(faqJsonLd(lang)),
        }}
      />
      <ViewTransition enter="page-fade" exit="page-fade" default="none">
        <HomeContent locale={lang} />
      </ViewTransition>
    </>
  )
}
