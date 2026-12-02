using Avalonia.Controls;
using Avalonia.Media;

namespace BigWalkVRInstaller
{
    // numbered setup step, label Tag holds the number shown until done
    public static class StepBadge
    {
        public static void Set(Border badge, TextBlock label, bool done)
        {
            badge.Background = App.Resource<IBrush>(done ? "GreenFill" : "Hover");
            badge.BorderBrush = App.Resource<IBrush>(done ? "GreenFillBorder" : "Stroke");
            label.Text = done ? "✓" : (string)label.Tag;
            label.Foreground = App.Resource<IBrush>(done ? "Green" : "TextDim");
        }
    }
}
