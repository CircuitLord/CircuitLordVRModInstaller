using System;
using System.Linq;
using System.Text.RegularExpressions;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Documents;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Media;

namespace BigWalkVRInstaller
{
    // a link inside LinkText text
    public sealed class LinkRun : Run
    {
        public LinkRun(string text, Uri uri) : base(text) => Uri = uri;

        public Uri Uri { get; }
    }

    // TextBlock text with http links turned into link runs, clicks bubble as LinkText.Click with the LinkRun as Source
    public static class LinkText
    {
        // trailing punctuation stays outside the link
        static readonly Regex Url = new Regex(@"https?://\S*[^\s.,!?:;)\]'""]");
        static readonly Cursor Hand = new Cursor(StandardCursorType.Hand);

        public static readonly AttachedProperty<string> TextProperty =
            AvaloniaProperty.RegisterAttached<TextBlock, string>("Text", typeof(LinkText));

        public static readonly RoutedEvent<RoutedEventArgs> ClickEvent =
            RoutedEvent.Register<RoutedEventArgs>("Click", RoutingStrategies.Bubble, typeof(LinkText));

        static LinkText()
        {
            TextProperty.Changed.AddClassHandler<TextBlock>(OnTextChanged);
            InputElement.PointerMovedEvent.AddClassHandler<TextBlock>((block, e) => Hover(block, LinkAt(block, e)));
            InputElement.PointerExitedEvent.AddClassHandler<TextBlock>((block, e) => Hover(block, null));
            InputElement.PointerReleasedEvent.AddClassHandler<TextBlock>(OnPointerReleased);
        }

        public static string GetText(TextBlock element) => element.GetValue(TextProperty);
        public static void SetText(TextBlock element, string value) => element.SetValue(TextProperty, value);

        static void OnTextChanged(TextBlock block, AvaloniaPropertyChangedEventArgs e)
        {
            var text = (string)e.NewValue ?? "";
            var inlines = new InlineCollection();
            var start = 0;
            foreach (Match match in Url.Matches(text))
            {
                // notes come from the manifest, malformed links stay plain text
                if (!Uri.TryCreate(match.Value, UriKind.Absolute, out var uri)) continue;
                inlines.Add(new Run(text.Substring(start, match.Index - start)));
                inlines.Add(new LinkRun(match.Value, uri) { Foreground = App.Resource<IBrush>("Accent"), TextDecorations = TextDecorations.Underline });
                start = match.Index + match.Length;
            }
            inlines.Add(new Run(text.Substring(start)));
            block.Inlines = inlines;
        }

        static LinkRun LinkAt(TextBlock block, PointerEventArgs e)
        {
            if (GetText(block) == null) return null;
            var hit = block.TextLayout.HitTestPoint(e.GetPosition(block) - new Point(block.Padding.Left, block.Padding.Top));
            if (!hit.IsInside) return null;
            var offset = 0;
            foreach (var run in block.Inlines.Cast<Run>())
            {
                offset += run.Text.Length;
                if (hit.TextPosition < offset) return run as LinkRun;
            }
            return null;
        }

        static void Hover(TextBlock block, LinkRun hovered)
        {
            if (GetText(block) == null) return;
            block.Cursor = hovered != null ? Hand : null;
            foreach (var link in block.Inlines.OfType<LinkRun>())
                link.Foreground = App.Resource<IBrush>(link == hovered ? "AccentHover" : "Accent");
        }

        static void OnPointerReleased(TextBlock block, PointerReleasedEventArgs e)
        {
            var link = LinkAt(block, e);
            if (link == null || e.InitialPressMouseButton != MouseButton.Left) return;
            block.RaiseEvent(new RoutedEventArgs(ClickEvent, link));
            e.Handled = true;
        }
    }
}
