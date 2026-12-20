import Link from "next/link"
import Image from "next/image"
import { FAQ } from "./faq"
import { Features } from "./features"
import { SupportedModels } from "./supported-models"
import type { Locale } from "@/lib/i18n"
import { DownloadButton } from "./download-button"
import { ScenarioDemo, AutoVideo, RevealObserver } from "./product-demos"
export function HomeContent({ locale }: { locale: Locale }) {
  return (
    <div className="marketing">
      <RevealObserver />
      <main id="main">
        <section
          className="wrap pt-12 text-center max-sm:pt-8"
          aria-labelledby="hero-title"
        >
          <h1
            id="hero-title"
            className="reveal mx-auto max-w-3xl font-sans font-normal tracking-normal text-muted-foreground max-sm:text-lg"
          >
            {locale === "en"
              ? "Open-source dictation for Mac and Windows"
              : "免费、轻量、开源的电脑语音输入工具"}
          </h1>
          <p className="reveal mt-3 font-heading text-display font-semibold tracking-[-0.045em] text-balance">
            {locale === "en" ? (
              <>
                Think freely.
                <br />
                Speak naturally.
              </>
            ) : (
              "慢慢想，随意说。"
            )}
          </p>
          <p className="reveal mx-auto mt-6 max-w-3xl leading-[1.8] text-balance break-keep text-muted-foreground max-sm:text-lg">
            {locale === "en" ? (
              <>
                <span className="block">
                  Voice typing with local models offline, or online models with
                  your own API&nbsp;key.
                </span>
                <span className="block">
                  Press a shortcut, speak, and the text lands in the app
                  you&apos;re using.
                </span>
              </>
            ) : (
              <>
                <span className="block">
                  下载本地模型离线识别，也可以自带 API&nbsp;Key 使用在线模型。
                </span>
                <span className="block">
                  按下快捷键说话，文字直接粘贴到正在用的应用里。
                </span>
              </>
            )}
          </p>
          <div className="reveal mt-8 flex flex-col items-center">
            <div className="flex flex-wrap gap-3">
              <DownloadButton platform="macos-arm64" secondary={false} />
              <DownloadButton platform="macos-x64" secondary={true} />
              <DownloadButton platform="windows-x64" secondary={true} />
            </div>
            <Link
              className="mt-5 inline-block text-sm hover:underline hover:underline-offset-4"
              href={`/${locale}/downloads#history-title`}
            >
              {locale === "en" ? "More versions →" : "更多版本 →"}
            </Link>
          </div>
          <AutoVideo locale={locale} />
        </section>
        <ScenarioDemo locale={locale} />
        <SupportedModels locale={locale} />
        <Features locale={locale} />
        <section
          id="faq"
          className="wrap section-space grid gap-10 lg:grid-cols-[.7fr_1.3fr] lg:gap-16"
          aria-labelledby="faq-title"
        >
          <div>
            <h2 id="faq-title" className="reveal text-head">
              {locale === "en" ? (
                <>{"A few more answers."}</>
              ) : (
                <>{"你可能还想知道。"}</>
              )}
            </h2>
            <Link
              className="mt-6 inline-block text-sm font-[550]"
              href={`/${locale}/docs`}
            >
              <span>
                {locale === "en" ? (
                  <>{"Read the docs ↗"}</>
                ) : (
                  <>{"查看配置文档 ↗"}</>
                )}
              </span>
            </Link>
          </div>
          <FAQ locale={locale} />
        </section>
        <section
          id="download"
          className="section-space bg-muted py-20 text-foreground"
        >
          <div className="wrap grid items-center gap-10 md:grid-cols-[1.3fr_.7fr]">
            <div>
              <h2 className="reveal text-display">
                {locale === "en" ? (
                  <>
                    {"Think it."}
                    <br />
                    {"Say it."}
                  </>
                ) : (
                  <>
                    {"下一句话，"}
                    <br />
                    {"试着说出来。"}
                  </>
                )}
              </h2>
              <div className="reveal mt-8">
                <div className="flex flex-wrap gap-3">
                  <DownloadButton platform="macos-arm64" secondary={false} />
                  <DownloadButton platform="macos-x64" secondary={true} />
                  <DownloadButton platform="windows-x64" secondary={true} />
                </div>
                <Link
                  className="mt-5 inline-block text-sm hover:underline hover:underline-offset-4"
                  href={`/${locale}/downloads#history-title`}
                >
                  {locale === "en" ? "More versions →" : "更多版本 →"}
                </Link>
              </div>
            </div>
            <Image
              sizes="(max-width: 768px) 100vw, 600px"
              className="mark-invert reveal w-full max-w-xs justify-self-end max-sm:max-w-48"
              src="/assets/mark.png"
              width={1024}
              height={1024}
              alt=""
            />
          </div>
        </section>
      </main>
    </div>
  )
}
