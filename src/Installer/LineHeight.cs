using System;
using System.Globalization;
using Avalonia.Data.Converters;

namespace BigWalkVRInstaller
{
    // whole pixel text lines rounded to nearest as in the WPF build, Avalonia rounds text height up
    public static class LineHeight
    {
        // Segoe UI line spacing, Linux uses it too so both platforms lay out alike
        const double Spacing = 1.33;

        public static readonly IValueConverter FromFontSize =
            new FuncValueConverter<double, double>(fontSize => Math.Round(fontSize * Spacing, MidpointRounding.AwayFromZero));
    }
}
