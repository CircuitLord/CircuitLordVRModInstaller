using System;
using System.Threading.Tasks;
using Avalonia;
using Avalonia.Animation;
using Avalonia.Animation.Easings;
using Avalonia.Controls;
using Avalonia.Controls.Shapes;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Media;
using Avalonia.Styling;

namespace BigWalkVRInstaller
{
    public partial class SupportFooter : UserControl
    {
        static readonly string[] ConfettiColors = { "Support", "AmberHover", "Green", "Accent", "Amber", "SupportHover" };
        static readonly TimeSpan BurstDuration = TimeSpan.FromSeconds(0.8);
        static readonly Animation Hop = KeyFrames(new[] { TranslateTransform.YProperty }, (0, 0), (0.16, -3), (0.27, 1), (0.45, 0));
        static readonly Animation Wiggle = KeyFrames(new[] { RotateTransform.AngleProperty }, (0, 0), (0.12, -18), (0.27, 14), (0.42, -7), (0.6, 0));
        static readonly Animation Squish = KeyFrames(new[] { ScaleTransform.ScaleXProperty, ScaleTransform.ScaleYProperty }, (0, 1), (0.12, 1.15), (0.27, 1.1), (0.42, 1));

        readonly Random _random = new Random();
        Point _pointer;

        // transform animations run on the visual, which animates the matching transform in its RenderTransform
        public SupportFooter()
        {
            InitializeComponent();
            SupportButton.RenderTransform = new TranslateTransform();
            Heart.RenderTransform = new TransformGroup { Children = { new ScaleTransform(), new RotateTransform() } };
        }

        public event EventHandler<RoutedEventArgs> Click { add => AddHandler(Button.ClickEvent, value); remove => RemoveHandler(Button.ClickEvent, value); }

        void Area_PointerMoved(object sender, PointerEventArgs e) => _pointer = e.GetPosition(Confetti);

        void Support_PointerEntered(object sender, PointerEventArgs e)
        {
            _ = Hop.RunAsync(SupportButton);
            _ = Wiggle.RunAsync(Heart);
            _ = Squish.RunAsync(Heart);
        }

        void Support_Click(object sender, RoutedEventArgs e)
        {
            for (var i = 0; i < 22; i++) SpawnConfetti(_pointer, App.Resource<IBrush>(ConfettiColors[i % ConfettiColors.Length]));
        }

        async void SpawnConfetti(Point origin, IBrush color)
        {
            var angle = _random.NextDouble() * Math.PI * 2;
            var distance = 40 + _random.NextDouble() * 50;
            var piece = new Rectangle { Width = 5, Height = 8, RadiusX = 1, RadiusY = 1, Fill = color, RenderTransform = new RotateTransform() };
            var left = origin.X - 2.5;
            var top = origin.Y - 4;
            Canvas.SetLeft(piece, left);
            Canvas.SetTop(piece, top);
            Confetti.Children.Add(piece);

            _ = Burst(piece, (RotateTransform.AngleProperty, 0, _random.NextDouble() * 720 - 360));
            await Burst(piece, (Canvas.LeftProperty, left, left + Math.Cos(angle) * distance),
                (Canvas.TopProperty, top, top + Math.Sin(angle) * distance - 30), (OpacityProperty, 1, 0));
            Confetti.Children.Remove(piece);
        }

        static Task Burst(Animatable target, params (AvaloniaProperty property, double from, double to)[] values)
        {
            var start = new KeyFrame { Cue = new Cue(0) };
            var end = new KeyFrame { Cue = new Cue(1) };
            foreach (var (property, from, to) in values)
            {
                start.Setters.Add(new Setter(property, from));
                end.Setters.Add(new Setter(property, to));
            }
            return new Animation { Duration = BurstDuration, Easing = new CubicEaseOut(), FillMode = FillMode.Forward, Children = { start, end } }.RunAsync(target);
        }

        // linear keyframes at times in seconds, the last one ends the animation
        static Animation KeyFrames(AvaloniaProperty[] properties, params (double seconds, double value)[] frames)
        {
            var duration = frames[frames.Length - 1].seconds;
            var animation = new Animation { Duration = TimeSpan.FromSeconds(duration) };
            foreach (var (seconds, value) in frames)
            {
                var frame = new KeyFrame { Cue = new Cue(seconds / duration) };
                foreach (var property in properties) frame.Setters.Add(new Setter(property, value));
                animation.Children.Add(frame);
            }
            return animation;
        }
    }
}
